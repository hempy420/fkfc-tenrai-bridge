//! The live screen, shown when the bridge is started in a terminal: figures, the table of rigs
//! and the newest log lines, redrawn a few times a second.
//!
//! Keys: `S` settings, `L` log, `R` restart, `Q` quit (both ask first), `Esc` back. In the
//! settings: Up/Down choose, Enter changes (a switch flips, anything else asks for a value). A
//! change is checked and saved to the settings file at once and used from the next start.

use crate::{
    FORK_VERSION,
    bans::Bans,
    clients::ClientAdmission,
    control::{Control, Stop},
    report,
    settings::{ItemView, Kind},
    stats::Stats,
};
use crossterm::{
    cursor::{Hide, MoveTo, Show},
    event::{self, Event, KeyCode, KeyEventKind, KeyModifiers},
    execute, queue,
    style::{Attribute, Color, Print, ResetColor, SetAttribute, SetForegroundColor},
    terminal::{self, Clear, ClearType, EnterAlternateScreen, LeaveAlternateScreen},
};
use serde_json::{Map, Value};
use std::{
    io::{self, Stdout, Write},
    sync::{Arc, atomic::Ordering},
    time::Duration,
};

const REDRAW: Duration = Duration::from_millis(250);
/// Log lines under the table on the first page, at least.
const MIN_LOG_ROWS: usize = 5;
const MAX_INPUT_CHARS: usize = 400;

pub(crate) struct Screen {
    pub(crate) control: Control,
    pub(crate) stats: Arc<Stats>,
    pub(crate) admission: Arc<ClientAdmission>,
    pub(crate) bans: Arc<Bans>,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Style {
    Normal,
    Bold,
    Good,
    Warn,
    Bad,
    Dim,
}

type Line = Vec<(Style, String)>;

fn line(style: Style, text: impl Into<String>) -> Line {
    vec![(style, text.into())]
}

enum Page {
    Main,
    Log {
        scroll: usize,
    },
    Settings {
        selected: usize,
        editing: Option<String>,
    },
    Ask(Stop),
}

/// Gives the terminal back however the screen ends.
struct Guard(Stdout);

impl Drop for Guard {
    fn drop(&mut self) {
        let _ = execute!(self.0, Show, LeaveAlternateScreen);
        let _ = terminal::disable_raw_mode();
    }
}

impl Screen {
    /// Runs until the operator quits or the bridge stops. Without a usable terminal the bridge
    /// carries on and prints its log.
    pub(crate) fn run(self) {
        let result = self.show();
        self.control.logs.set_console(true);
        match result {
            Ok(Some(stop)) => self.control.request(stop),
            Ok(None) => {}
            Err(error) => tracing::warn!("the screen stopped ({error}); carrying on without it"),
        }
    }

    fn show(&self) -> io::Result<Option<Stop>> {
        terminal::enable_raw_mode()?;
        let mut guard = Guard(io::stdout());
        execute!(guard.0, EnterAlternateScreen, Hide)?;
        self.control.logs.set_console(false);
        let mut page = Page::Main;
        let mut message = String::new();
        loop {
            if self.control.closing.load(Ordering::Relaxed) {
                return Ok(None);
            }
            let items = self.items();
            self.draw(&mut guard.0, &page, &items, &message)?;
            if !event::poll(REDRAW)? {
                continue;
            }
            let Event::Key(key) = event::read()? else {
                continue;
            };
            if key.kind != KeyEventKind::Press {
                continue;
            }
            if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
                page = Page::Ask(Stop::Stopped);
                continue;
            }
            let letter = match key.code {
                KeyCode::Char(letter) => Some(letter.to_ascii_lowercase()),
                _ => None,
            };
            match &mut page {
                Page::Ask(stop) => {
                    if letter == Some('y') {
                        return Ok(Some(*stop));
                    }
                    page = Page::Main;
                }
                Page::Settings {
                    selected,
                    editing: Some(text),
                } => match key.code {
                    KeyCode::Enter => {
                        if let Some(item) = items.get(*selected) {
                            message = self.change(item, Value::String(text.clone()));
                        }
                        page = Page::Settings {
                            selected: *selected,
                            editing: None,
                        };
                    }
                    KeyCode::Esc => {
                        page = Page::Settings {
                            selected: *selected,
                            editing: None,
                        };
                    }
                    KeyCode::Backspace => {
                        text.pop();
                    }
                    KeyCode::Char(character) if text.chars().count() < MAX_INPUT_CHARS => {
                        text.push(character);
                    }
                    _ => {}
                },
                Page::Settings {
                    selected,
                    editing: None,
                } => match (key.code, letter) {
                    (KeyCode::Up, _) => *selected = selected.saturating_sub(1),
                    (KeyCode::Down, _) => {
                        *selected = (*selected + 1).min(items.len().saturating_sub(1));
                    }
                    (KeyCode::Enter, _) => match items.get(*selected) {
                        Some(item) if item.locked => {
                            message = format!(
                                "{} is set on the command line; change it there",
                                item.label
                            );
                        }
                        Some(item) if item.kind == Kind::Switch => {
                            let on = item.value == Value::Bool(true);
                            message = self.change(item, Value::Bool(!on));
                        }
                        Some(item) => {
                            page = Page::Settings {
                                selected: *selected,
                                editing: Some(item.text()),
                            };
                        }
                        None => {}
                    },
                    (KeyCode::Esc, _) => page = Page::Main,
                    (_, Some('l')) => page = Page::Log { scroll: 0 },
                    (_, Some('r')) => page = Page::Ask(Stop::Restart),
                    (_, Some('q')) => page = Page::Ask(Stop::Stopped),
                    _ => {}
                },
                Page::Log { scroll } => match (key.code, letter) {
                    (KeyCode::Up, _) => *scroll += 1,
                    (KeyCode::Down, _) => *scroll = scroll.saturating_sub(1),
                    (KeyCode::PageUp, _) => *scroll += 20,
                    (KeyCode::PageDown, _) => *scroll = scroll.saturating_sub(20),
                    (KeyCode::Esc, _) => page = Page::Main,
                    (_, Some('s')) => {
                        page = Page::Settings {
                            selected: 0,
                            editing: None,
                        }
                    }
                    (_, Some('r')) => page = Page::Ask(Stop::Restart),
                    (_, Some('q')) => page = Page::Ask(Stop::Stopped),
                    _ => {}
                },
                Page::Main => match letter {
                    Some('s') => {
                        message.clear();
                        page = Page::Settings {
                            selected: 0,
                            editing: None,
                        };
                    }
                    Some('l') => page = Page::Log { scroll: 0 },
                    Some('r') => page = Page::Ask(Stop::Restart),
                    Some('q') => page = Page::Ask(Stop::Stopped),
                    _ => {}
                },
            }
        }
    }

    fn items(&self) -> Vec<ItemView> {
        self.control
            .settings
            .as_ref()
            .and_then(|settings| settings.view().ok())
            .unwrap_or_default()
    }

    /// Saves one change and says what happened.
    fn change(&self, item: &ItemView, value: Value) -> String {
        let Some(settings) = &self.control.settings else {
            return "there is no settings file to write to".to_owned();
        };
        let mut changes = Map::new();
        changes.insert(item.key.to_owned(), value);
        match settings.apply(&changes) {
            Ok(()) => {
                tracing::info!("setting {} changed on the screen", item.key);
                format!("{} saved. R restarts the bridge to use it.", item.label)
            }
            Err(reason) => format!("Not saved: {reason}"),
        }
    }

    fn draw(
        &self,
        out: &mut Stdout,
        page: &Page,
        items: &[ItemView],
        message: &str,
    ) -> io::Result<()> {
        let (columns, rows) = terminal::size().unwrap_or((120, 40));
        let (width, height) = (usize::from(columns), usize::from(rows));
        let body = height.saturating_sub(1);
        let mut lines: Vec<Line> = Vec::new();
        match page {
            Page::Main | Page::Ask(_) => {
                let summary = self
                    .stats
                    .summary(self.admission.connections(), self.bans.active());
                let mut title = vec![
                    (Style::Bold, format!("FKFC Tenrai Bridge {FORK_VERSION}")),
                    (
                        Style::Dim,
                        format!(
                            "  independent fork  |  {}  |  up {}",
                            summary.network,
                            span(summary.uptime_seconds)
                        ),
                    ),
                ];
                if self.restart_needed() {
                    title.push((
                        Style::Warn,
                        "  |  saved settings wait for a restart (R)".into(),
                    ));
                }
                lines.push(title);
                lines.push(Vec::new());
                let table = report::lines(&summary, &self.stats.workers());
                for (index, text) in table.iter().enumerate() {
                    let style = match index {
                        0 if summary.height.is_none() => Style::Warn,
                        0 => Style::Good,
                        1 => Style::Dim,
                        _ if text.ends_with("offline") => Style::Dim,
                        _ => Style::Normal,
                    };
                    lines.push(line(style, text.trim_start()));
                }
                if table.len() == 1 {
                    lines.push(line(Style::Dim, "No rig is connected."));
                }
                let room = body.saturating_sub(lines.len() + 2).max(MIN_LOG_ROWS);
                lines.truncate(body.saturating_sub(room + 2));
                lines.push(Vec::new());
                lines.push(line(Style::Bold, "Log"));
                for text in self.control.logs.lines(room) {
                    lines.push(log_line(&text));
                }
            }
            Page::Log { scroll } => {
                lines.push(line(
                    Style::Bold,
                    "Log (Up/Down/PgUp/PgDn scroll, Esc back)",
                ));
                let all = self.control.logs.lines(usize::MAX);
                let room = body.saturating_sub(1);
                let end = all.len().saturating_sub((*scroll).min(all.len()));
                let start = end.saturating_sub(room);
                lines.extend(all[start..end].iter().map(|text| log_line(text)));
            }
            Page::Settings { selected, editing } => {
                lines.push(line(
                    Style::Bold,
                    "Settings (Up/Down choose, Enter change, Esc back)",
                ));
                let file = self.control.settings.as_ref().map_or_else(
                    || "no settings file".to_owned(),
                    |settings| settings.path().display().to_string(),
                );
                lines.push(line(
                    Style::Dim,
                    format!("Saved to {file} and used from the next start (R restarts)."),
                ));
                lines.push(Vec::new());
                // Keep the chosen row on the screen.
                let room = body.saturating_sub(6);
                let first = selected.saturating_sub(room.saturating_sub(1));
                let mut group = "";
                for (index, item) in items.iter().enumerate().skip(first) {
                    if item.group != group {
                        group = item.group;
                        lines.push(line(Style::Dim, group));
                    }
                    let chosen = index == *selected;
                    let value = match editing {
                        Some(text) if chosen => format!("{text}_"),
                        _ => match item.text() {
                            text if text.is_empty() => "-".to_owned(),
                            text => text,
                        },
                    };
                    let style = match (&item.value, item.locked) {
                        (_, true) => Style::Dim,
                        (Value::Bool(true), _) => Style::Good,
                        _ => Style::Normal,
                    };
                    lines.push(vec![
                        (
                            Style::Bold,
                            format!("{} {:<36}", if chosen { ">" } else { " " }, item.label),
                        ),
                        (style, value),
                        (
                            Style::Dim,
                            if item.locked { "  (command line)" } else { "" }.to_owned(),
                        ),
                    ]);
                    if chosen {
                        lines.push(line(Style::Dim, format!("    {}", item.help)));
                    }
                }
                if items.is_empty() {
                    lines.push(line(Style::Warn, "The settings file cannot be read."));
                }
            }
        }
        let footer = match page {
            Page::Ask(Stop::Restart) => line(
                Style::Warn,
                "Restart the bridge? Rigs reconnect in a few seconds. Y = yes, any other key = no",
            ),
            Page::Ask(Stop::Stopped) => line(
                Style::Warn,
                "Stop the bridge? Y = yes, any other key = carry on",
            ),
            _ if !message.is_empty() => line(Style::Normal, message),
            _ => line(Style::Dim, "S settings | L log | R restart | Q quit"),
        };
        for row in 0..body {
            let empty = Vec::new();
            put(
                out,
                row,
                lines.get(row).unwrap_or(&empty),
                width,
                self.control.color,
            )?;
        }
        put(out, body, &footer, width, self.control.color)?;
        out.flush()
    }

    fn restart_needed(&self) -> bool {
        self.control
            .settings
            .as_ref()
            .is_some_and(|settings| settings.restart_needed())
    }
}

fn log_line(text: &str) -> Line {
    let style = if text.contains(" WARN ") {
        Style::Warn
    } else if text.contains(" ERROR ") {
        Style::Bad
    } else {
        Style::Normal
    };
    line(style, text)
}

fn span(seconds: u64) -> String {
    match seconds {
        0..=59 => format!("{seconds} s"),
        60..=3_599 => format!("{} min", seconds / 60),
        3_600..=86_399 => format!("{} h {} min", seconds / 3_600, seconds % 3_600 / 60),
        _ => format!("{} d {} h", seconds / 86_400, seconds % 86_400 / 3_600),
    }
}

fn put(out: &mut Stdout, row: usize, line: &Line, width: usize, color: bool) -> io::Result<()> {
    let row = u16::try_from(row).unwrap_or(u16::MAX);
    queue!(out, MoveTo(0, row), Clear(ClearType::CurrentLine))?;
    let mut used = 0;
    for (style, text) in line {
        let room = width.saturating_sub(used);
        if room == 0 {
            break;
        }
        let text: String = text.chars().take(room).collect();
        used += text.chars().count();
        if color {
            let tone = match style {
                Style::Normal | Style::Bold => None,
                Style::Good => Some(Color::Green),
                Style::Warn => Some(Color::Yellow),
                Style::Bad => Some(Color::Red),
                Style::Dim => Some(Color::DarkGrey),
            };
            if let Some(tone) = tone {
                queue!(out, SetForegroundColor(tone))?;
            }
            if *style == Style::Bold {
                queue!(out, SetAttribute(Attribute::Bold))?;
            }
        }
        queue!(out, Print(text))?;
        if color {
            queue!(out, ResetColor, SetAttribute(Attribute::Reset))?;
        }
    }
    Ok(())
}
