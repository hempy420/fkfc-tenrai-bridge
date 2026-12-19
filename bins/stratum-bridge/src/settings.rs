//! The settings pages of the screen and the dashboard.
//!
//! Both edit the settings file, the JSON with one entry per command-line option. A change is
//! first checked exactly as a start would check it (the same option parser, the same rules), so
//! a file that was saved is a file the bridge starts with. Changes take effect at the next
//! start; the pages offer the restart. An option given on the command line wins over the file,
//! so the pages show it locked.

use crate::{BridgeConfig, Cli};
use clap::{CommandFactory, Parser};
use serde::Serialize;
use serde_json::{Map, Value};
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Kind {
    Switch,
    Text,
    List,
}

pub(crate) struct Item {
    pub(crate) key: &'static str,
    pub(crate) group: &'static str,
    pub(crate) label: &'static str,
    pub(crate) help: &'static str,
    pub(crate) kind: Kind,
}

const fn item(
    key: &'static str,
    group: &'static str,
    label: &'static str,
    kind: Kind,
    help: &'static str,
) -> Item {
    Item {
        key,
        group,
        label,
        help,
        kind,
    }
}

const DIFFICULTY: &str = "Share difficulty";
const ACCESS: &str = "Who may connect";
const BANS: &str = "Bans";
const NODE: &str = "Node";
const FEE: &str = "Fee and tag";
const DISPLAY: &str = "Display";

/// What the pages may change. Files, passwords and the dashboard's own address are left to the
/// settings file and the command line.
pub(crate) const ITEMS: [Item; 26] = [
    item(
        "start-difficulty",
        DIFFICULTY,
        "Start difficulty",
        Kind::Text,
        "The share difficulty a new rig starts at. A rig that reconnects within a day starts at its last one.",
    ),
    item(
        "min-difficulty",
        DIFFICULTY,
        "Lowest difficulty",
        Kind::Text,
        "The lowest share difficulty a rig can get, also when it asks for one with d=<n>.",
    ),
    item(
        "max-difficulty",
        DIFFICULTY,
        "Highest difficulty",
        Kind::Text,
        "The highest share difficulty. Empty means the network difficulty.",
    ),
    item(
        "share-interval",
        DIFFICULTY,
        "Seconds between shares",
        Kind::Text,
        "The time between two shares of one rig that the automatic difficulty aims for.",
    ),
    item(
        "allow-share-difficulty-above-network",
        DIFFICULTY,
        "Allow above network difficulty",
        Kind::Switch,
        "Lets a share be harder than a block. Leave off unless you know you need it.",
    ),
    item(
        "listen",
        ACCESS,
        "Plain stratum addresses",
        Kind::List,
        "IP:PORT the plain stratum port listens on. Another address than 127.0.0.1 needs \"Plain stratum on the LAN\".",
    ),
    item(
        "plain-lan",
        ACCESS,
        "Plain stratum on the LAN",
        Kind::Switch,
        "Lets the plain port take rigs from your own network. Private addresses only; never forward this port from the internet.",
    ),
    item(
        "listen-tls",
        ACCESS,
        "Encrypted stratum addresses",
        Kind::List,
        "IP:PORT for stratum over TLS. The bridge makes its own certificate unless one is set in the settings file.",
    ),
    item(
        "listen-v2-tls",
        ACCESS,
        "Encrypted v2 addresses",
        Kind::List,
        "IP:PORT for the v2 protocol, always over TLS.",
    ),
    item(
        "tls-name",
        ACCESS,
        "Names in the certificate",
        Kind::List,
        "Host names or IPs miners connect to, written into the certificate the bridge makes.",
    ),
    item(
        "allow",
        ACCESS,
        "Allowed addresses",
        Kind::List,
        "Only these addresses or ranges may mine, e.g. 192.168.1.0/24. Empty: every private address on a plain LAN port, everyone on an encrypted one.",
    ),
    item(
        "public",
        ACCESS,
        "Open to everyone",
        Kind::Switch,
        "Accept miners from anywhere without a password, on encrypted ports.",
    ),
    item(
        "max-clients",
        ACCESS,
        "Most connections",
        Kind::Text,
        "Connections the bridge takes in total.",
    ),
    item(
        "max-clients-per-ip",
        ACCESS,
        "Most connections per address",
        Kind::Text,
        "Connections from one address.",
    ),
    item(
        "autoban",
        BANS,
        "Ban bad miners",
        Kind::Switch,
        "Ban an address that sends too many invalid shares or bad requests.",
    ),
    item(
        "ban-time",
        BANS,
        "Ban length in seconds",
        Kind::Text,
        "How long a ban lasts.",
    ),
    item(
        "ban-invalid-percent",
        BANS,
        "Invalid shares for a ban, percent",
        Kind::Text,
        "The part of a batch of shares that must be invalid.",
    ),
    item(
        "ban-check-shares",
        BANS,
        "Shares in a batch",
        Kind::Text,
        "How many shares are looked at together.",
    ),
    item(
        "node",
        NODE,
        "Node",
        Kind::Text,
        "HOST:PORT of the node's mining control. Empty: this machine.",
    ),
    item(
        "backup-node",
        NODE,
        "Backup nodes",
        Kind::List,
        "Used in this order while the main node is down or not synced.",
    ),
    item(
        "dev-fee-percent",
        FEE,
        "Developer fee, percent",
        Kind::Text,
        "0 to 5; 0 turns it off. Only miners that send devfee in their password pay it: one of their blocks in 200 at 0.5.",
    ),
    item(
        "tag",
        FEE,
        "Block tag",
        Kind::Text,
        "Written into every block instead of each miner's own tag, e.g. a pool name.",
    ),
    item(
        "explorer-url",
        DISPLAY,
        "Block explorer",
        Kind::Text,
        "Where the dashboard links blocks to. Empty turns the links off.",
    ),
    item(
        "stats-interval",
        DISPLAY,
        "Seconds between log tables",
        Kind::Text,
        "How often the table of rigs is written to the log.",
    ),
    item(
        "no-color",
        DISPLAY,
        "No colours",
        Kind::Switch,
        "Plain text on the screen and in the log.",
    ),
    item(
        "no-screen",
        DISPLAY,
        "No live screen",
        Kind::Switch,
        "Print only the log when started in a terminal.",
    ),
];

#[derive(Clone, Debug, Serialize)]
pub(crate) struct ItemView {
    pub(crate) key: &'static str,
    pub(crate) group: &'static str,
    pub(crate) label: &'static str,
    pub(crate) help: &'static str,
    pub(crate) kind: Kind,
    /// A switch is true or false, a list is a list of texts, anything else a text.
    pub(crate) value: Value,
    pub(crate) default: String,
    /// Given on the command line, which wins over the file.
    pub(crate) locked: bool,
}

impl ItemView {
    /// The value as one line of text.
    pub(crate) fn text(&self) -> String {
        match &self.value {
            Value::Bool(on) => if *on { "on" } else { "off" }.to_owned(),
            Value::Array(items) => items
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", "),
            Value::String(text) => text.clone(),
            _ => String::new(),
        }
    }
}

pub struct SettingsFile {
    path: PathBuf,
    /// The command line the bridge was started with.
    args: Vec<OsString>,
    changed: AtomicBool,
    /// One change at a time.
    writing: Mutex<()>,
}

impl SettingsFile {
    pub fn new(path: PathBuf, args: Vec<OsString>) -> Self {
        Self {
            path,
            args,
            changed: AtomicBool::new(false),
            writing: Mutex::new(()),
        }
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// A change was saved that the running bridge does not use yet.
    pub(crate) fn restart_needed(&self) -> bool {
        self.changed.load(Ordering::Relaxed)
    }

    fn entries(&self) -> Result<Map<String, Value>, String> {
        let text = match std::fs::read_to_string(&self.path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Map::new()),
            Err(error) => return Err(format!("cannot read {}: {error}", self.path.display())),
        };
        match serde_json::from_str(&text) {
            Ok(Value::Object(entries)) => Ok(entries),
            Ok(_) => Err(format!("{} must be a JSON object", self.path.display())),
            Err(error) => Err(format!(
                "{} is not valid JSON: {error}",
                self.path.display()
            )),
        }
    }

    pub(crate) fn view(&self) -> Result<Vec<ItemView>, String> {
        let entries = self.entries()?;
        let command = Cli::command();
        Ok(ITEMS
            .iter()
            .map(|item| {
                let default = command
                    .get_arguments()
                    .find(|arg| arg.get_long() == Some(item.key))
                    .map(|arg| {
                        arg.get_default_values()
                            .iter()
                            .map(|value| value.to_string_lossy().into_owned())
                            .collect::<Vec<_>>()
                            .join(", ")
                    })
                    .unwrap_or_default();
                let given = command_line(&self.args, item.key);
                let value = match (&given, entries.get(item.key)) {
                    (Some(values), _) => shaped(item.kind, values.clone()),
                    (None, Some(value)) => shaped(item.kind, texts(value)),
                    (None, None) => shaped(item.kind, Vec::new()),
                };
                let value = match (item.kind, value) {
                    (Kind::Switch, _) if given.is_some() => Value::Bool(true),
                    (Kind::Switch, _) => {
                        Value::Bool(entries.get(item.key) == Some(&Value::Bool(true)))
                    }
                    (Kind::Text, Value::String(text)) if text.is_empty() => {
                        Value::String(default.clone())
                    }
                    (_, value) => value,
                };
                ItemView {
                    key: item.key,
                    group: item.group,
                    label: item.label,
                    help: item.help,
                    kind: item.kind,
                    value,
                    default,
                    locked: given.is_some(),
                }
            })
            .collect())
    }

    /// Checks the changes as a start would and saves them. Nothing is saved when one is wrong.
    pub(crate) fn apply(&self, changes: &Map<String, Value>) -> Result<(), String> {
        let _writing = self.writing.lock().map_err(|_| "settings are busy")?;
        let mut entries = self.entries()?;
        for (key, value) in changes {
            let Some(item) = ITEMS.iter().find(|item| item.key == key) else {
                return Err(format!("{key} is not a setting these pages change"));
            };
            if command_line(&self.args, item.key).is_some() {
                return Err(format!(
                    "{} is set on the command line, which wins over the settings file; change it there",
                    item.label
                ));
            }
            let new = match (item.kind, value) {
                (Kind::Switch, Value::Bool(on)) => Value::Bool(*on),
                (Kind::Switch, _) => return Err(format!("{} is on or off", item.label)),
                (Kind::Text, Value::String(text)) => match text.trim() {
                    "" => Value::Null,
                    text => Value::String(clean(item, text)?),
                },
                (Kind::List, Value::String(text)) => list(item, split(text))?,
                (Kind::List, Value::Array(items)) => {
                    list(item, texts(&Value::Array(items.clone())))?
                }
                _ => return Err(format!("{} takes text", item.label)),
            };
            entries.insert(item.key.to_owned(), new);
        }
        let text = serde_json::to_string_pretty(&Value::Object(entries))
            .map_err(|error| error.to_string())?
            + "\n";
        let mut draft = self.path.clone().into_os_string();
        draft.push(".new");
        let draft = PathBuf::from(draft);
        std::fs::write(&draft, text)
            .map_err(|error| format!("cannot write {}: {error}", draft.display()))?;
        let checked = self.check(&draft);
        if let Err(reason) = checked {
            let _ = std::fs::remove_file(&draft);
            return Err(reason);
        }
        std::fs::rename(&draft, &self.path)
            .map_err(|error| format!("cannot write {}: {error}", self.path.display()))?;
        self.changed.store(true, Ordering::Relaxed);
        Ok(())
    }

    /// Whether the bridge would start with this file and its command line.
    fn check(&self, file: &Path) -> Result<(), String> {
        let args = tenrai_mining::config::merge(self.args.clone(), file)
            .map_err(|error| error.to_string())?;
        let cli = Cli::try_parse_from(args).map_err(|error| {
            let text = error.render().to_string();
            text.lines()
                .map(str::trim)
                .find(|line| !line.is_empty())
                .unwrap_or("the settings do not fit")
                .trim_start_matches("error: ")
                .to_owned()
        })?;
        BridgeConfig::build(&cli, self.path.parent())
            .map(|_| ())
            .map_err(|error| format!("{error:#}"))
    }
}

fn clean(item: &Item, text: &str) -> Result<String, String> {
    if text.len() > 512 || text.starts_with('-') || text.chars().any(char::is_control) {
        return Err(format!("{} does not take that text", item.label));
    }
    Ok(text.to_owned())
}

fn list(item: &Item, values: Vec<String>) -> Result<Value, String> {
    if values.len() > 64 {
        return Err(format!("{} takes at most 64 entries", item.label));
    }
    let values = values
        .iter()
        .map(|value| clean(item, value).map(Value::String))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(if values.is_empty() {
        Value::Null
    } else {
        Value::Array(values)
    })
}

fn split(text: &str) -> Vec<String> {
    text.split([',', '\n', ' ', ';'])
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(str::to_owned)
        .collect()
}

fn texts(value: &Value) -> Vec<String> {
    match value {
        Value::String(text) => vec![text.clone()],
        Value::Number(number) => vec![number.to_string()],
        Value::Array(items) => items.iter().flat_map(texts).collect(),
        _ => Vec::new(),
    }
}

fn shaped(kind: Kind, values: Vec<String>) -> Value {
    match kind {
        Kind::Switch => Value::Bool(false),
        Kind::Text => Value::String(values.into_iter().next_back().unwrap_or_default()),
        Kind::List => Value::Array(
            values
                .iter()
                .flat_map(|value| split(value))
                .map(Value::String)
                .collect(),
        ),
    }
}

/// The values the command line gives an option; `None` when it does not name it.
fn command_line(args: &[OsString], key: &str) -> Option<Vec<String>> {
    let names: &[&str] = match key {
        "listen" => &["--listen", "--bind", "-l"],
        "node" => &["--node", "--node-address", "-s"],
        _ => &[],
    };
    let long = format!("--{key}");
    let is = |name: &str| name == long || names.contains(&name);
    let mut values = None;
    let mut args = args.iter().skip(1).map(|arg| arg.to_string_lossy());
    while let Some(arg) = args.next() {
        if let Some((name, value)) = arg.split_once('=')
            && is(name)
        {
            values.get_or_insert_with(Vec::new).push(value.to_owned());
        } else if is(&arg) {
            let found = values.get_or_insert_with(Vec::new);
            if !ITEMS
                .iter()
                .any(|item| item.key == key && item.kind == Kind::Switch)
                && let Some(value) = args.next()
            {
                found.push(value.into_owned());
            }
        }
    }
    values
}

#[cfg(test)]
#[path = "tests/settings.rs"]
mod tests;
