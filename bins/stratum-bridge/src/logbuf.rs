//! Keeps the last log lines in memory for the screen and the dashboard's log page, and passes
//! them on to the console unless the screen has taken it over.

use std::{
    collections::VecDeque,
    io::{self, Write},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

/// Lines kept; older ones are in the journal or the log file.
const KEPT_LINES: usize = 2_000;
const MAX_LINE_CHARS: usize = 1_000;

#[derive(Clone)]
pub struct LogSink(Arc<Inner>);

struct Inner {
    lines: Mutex<VecDeque<String>>,
    console: AtomicBool,
}

impl Default for LogSink {
    fn default() -> Self {
        Self(Arc::new(Inner {
            lines: Mutex::new(VecDeque::new()),
            console: AtomicBool::new(true),
        }))
    }
}

impl LogSink {
    /// One writer per log event; the event is passed on when the writer is dropped.
    pub fn writer(&self) -> LineWriter {
        LineWriter {
            sink: self.clone(),
            bytes: Vec::new(),
        }
    }

    /// The screen turns the console off while it is up.
    pub(crate) fn set_console(&self, on: bool) {
        self.0.console.store(on, Ordering::Relaxed);
    }

    /// The newest `count` lines, oldest first.
    pub(crate) fn lines(&self, count: usize) -> Vec<String> {
        let Ok(lines) = self.0.lines.lock() else {
            return Vec::new();
        };
        let skip = lines.len().saturating_sub(count);
        lines.iter().skip(skip).cloned().collect()
    }

    fn take(&self, bytes: &[u8]) {
        if self.0.console.load(Ordering::Relaxed) {
            let mut out = io::stdout().lock();
            let _ = out.write_all(bytes);
            let _ = out.flush();
        }
        let text = plain(&String::from_utf8_lossy(bytes));
        let Ok(mut lines) = self.0.lines.lock() else {
            return;
        };
        for line in text.lines().filter(|line| !line.trim().is_empty()) {
            if lines.len() == KEPT_LINES {
                lines.pop_front();
            }
            lines.push_back(line.chars().take(MAX_LINE_CHARS).collect());
        }
    }
}

pub struct LineWriter {
    sink: LogSink,
    bytes: Vec<u8>,
}

impl Write for LineWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for LineWriter {
    fn drop(&mut self) {
        if !self.bytes.is_empty() {
            self.sink.take(&self.bytes);
        }
    }
}

/// Drops colour escapes and other control characters, so a kept line is plain text.
pub(crate) fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(character) = chars.next() {
        match character {
            '\u{1b}' => {
                // CSI: ESC [ parameters, ended by a letter.
                if chars.next() == Some('[') {
                    for end in chars.by_ref() {
                        if end.is_ascii_alphabetic() {
                            break;
                        }
                    }
                }
            }
            '\n' => out.push('\n'),
            '\t' => out.push(' '),
            other if other.is_control() => {}
            other => out.push(other),
        }
    }
    out
}

#[cfg(test)]
#[path = "tests/logbuf.rs"]
mod tests;
