//! What the screen and the dashboard's settings pages share with the running bridge: the kept
//! log lines, the settings file, the admin password and the request to stop or restart.

use crate::{Cli, logbuf::LogSink, settings::SettingsFile};
use anyhow::{Context, Result, bail};
use std::{
    ffi::OsString,
    io::IsTerminal,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;
use tenrai_primitives::{Hash384, sha384_domain_hash};
use tokio::sync::watch;

const ADMIN_DOMAIN: &[u8] = b"FKFC_TENRAI_BRIDGE_ADMIN_V1";
const MIN_PASSWORD_CHARS: usize = 8;
/// Wrong passwords before the settings pages lock, and for how long.
const MAX_FAILURES: u32 = 10;
const LOCKED_FOR: Duration = Duration::from_secs(300);

/// How a run ended.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Stop {
    Stopped,
    /// The operator asked for a restart from a settings page: start again with the same command
    /// line, so the saved settings are read.
    Restart,
}

#[derive(Clone)]
pub struct Control {
    pub(crate) logs: LogSink,
    pub(crate) settings: Option<Arc<SettingsFile>>,
    admin: Option<Hash384>,
    failures: Arc<Mutex<(u32, Instant)>>,
    pub(crate) screen: bool,
    pub(crate) color: bool,
    request: watch::Sender<Option<Stop>>,
    /// Set when the bridge stops, so the screen gives the terminal back.
    pub(crate) closing: Arc<AtomicBool>,
}

impl Default for Control {
    fn default() -> Self {
        Self {
            logs: LogSink::default(),
            settings: None,
            admin: None,
            failures: Arc::new(Mutex::new((0, Instant::now()))),
            screen: false,
            color: false,
            request: watch::channel(None).0,
            closing: Arc::new(AtomicBool::new(false)),
        }
    }
}

/// What a password check found.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Access {
    Granted,
    /// No `--admin-password-file`.
    Off,
    Wrong,
    /// Too many wrong passwords; wait.
    Locked,
}

impl Control {
    /// `args` is the command line as started, kept for the settings check and the restart.
    pub fn from_cli(cli: &Cli, args: Vec<OsString>, logs: LogSink) -> Result<Self> {
        let admin = match &cli.admin_password_file {
            Some(path) => {
                let text = std::fs::read_to_string(path).with_context(|| {
                    format!("cannot read --admin-password-file {}", path.display())
                })?;
                let password = text.trim();
                if password.chars().count() < MIN_PASSWORD_CHARS {
                    bail!(
                        "the admin password in {} must have at least {MIN_PASSWORD_CHARS} characters",
                        path.display()
                    );
                }
                Some(digest(password))
            }
            None => None,
        };
        let terminal = std::io::stdout().is_terminal() && std::io::stdin().is_terminal();
        Ok(Self {
            logs,
            settings: cli
                .settings_file
                .clone()
                .map(|path| Arc::new(SettingsFile::new(path, args))),
            admin,
            screen: terminal && !cli.no_screen && !cli.check,
            color: !cli.no_color,
            ..Self::default()
        })
    }

    pub(crate) fn admin_enabled(&self) -> bool {
        self.admin.is_some()
    }

    pub(crate) fn access(&self, given: Option<&str>) -> Access {
        let Some(expected) = &self.admin else {
            return Access::Off;
        };
        let Ok(mut failures) = self.failures.lock() else {
            return Access::Locked;
        };
        if failures.1.elapsed() >= LOCKED_FOR {
            failures.0 = 0;
        }
        if failures.0 >= MAX_FAILURES {
            return Access::Locked;
        }
        let right = given
            .is_some_and(|given| bool::from(expected.as_bytes().ct_eq(digest(given).as_bytes())));
        if right {
            return Access::Granted;
        }
        if given.is_some() {
            if failures.0 == 0 {
                failures.1 = Instant::now();
            }
            failures.0 += 1;
        }
        Access::Wrong
    }

    pub(crate) fn request(&self, stop: Stop) {
        self.request.send_replace(Some(stop));
    }

    /// Waits until a page asks the bridge to stop or restart.
    pub(crate) async fn requested(&self) -> Stop {
        let mut requests = self.request.subscribe();
        loop {
            if let Some(stop) = *requests.borrow_and_update() {
                return stop;
            }
            if requests.changed().await.is_err() {
                std::future::pending::<()>().await;
            }
        }
    }

    pub(crate) fn close(&self) {
        self.closing.store(true, Ordering::Relaxed);
    }
}

fn digest(password: &str) -> Hash384 {
    sha384_domain_hash(ADMIN_DOMAIN, &[password.as_bytes()])
}

#[cfg(test)]
#[path = "tests/control.rs"]
mod tests;
