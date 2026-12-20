//! Rotating file logger plus a bounded in-memory buffer for the Logs tab.

use crate::config::{path_in_app_dir, LOG_FILE, LOG_OLD_FILE};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};
use tracing_subscriber::fmt::MakeWriter;

const MAX_LOG_BYTES: u64 = 2 * 1024 * 1024;
const MAX_LOG_LINES: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Info,
    Warn,
    Error,
    Chat,
}

#[derive(Debug, Clone)]
pub struct LogLine {
    pub time: String,
    pub level: Level,
    pub text: String,
}

pub struct LogBuffer {
    lines: std::collections::VecDeque<LogLine>,
}

impl LogBuffer {
    pub fn new() -> Self {
        Self {
            lines: std::collections::VecDeque::with_capacity(MAX_LOG_LINES),
        }
    }

    pub fn push(&mut self, level: Level, text: String) {
        let time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| {
                let secs = d.as_secs() % 86_400;
                format!("{:02}:{:02}:{:02}", secs / 3600, (secs / 60) % 60, secs % 60)
            })
            .unwrap_or_else(|_| "--:--:--".to_owned());
        if self.lines.len() >= MAX_LOG_LINES {
            self.lines.pop_front();
        }
        self.lines.push_back(LogLine { time, level, text });
    }

    pub fn clear(&mut self) {
        self.lines.clear();
    }

    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &LogLine> {
        self.lines.iter()
    }
}

/// A file writer that rotates `app.log` to `app.log.old` before it grows too
/// large. Rotation is entirely in std, so no extra crate is needed.
struct RotatingWriter {
    file: Option<File>,
    path: PathBuf,
    old_path: PathBuf,
    bytes: u64,
}

impl RotatingWriter {
    fn new() -> Self {
        let path = path_in_app_dir(LOG_FILE);
        let old_path = path_in_app_dir(LOG_OLD_FILE);
        let (file, bytes) = match OpenOptions::new().create(true).append(true).open(&path) {
            Ok(file) => {
                let size = file.metadata().map(|m| m.len()).unwrap_or(0);
                (Some(file), size)
            }
            Err(_) => (None, 0),
        };
        Self { file, path, old_path, bytes }
    }

    fn rotate(&mut self) {
        self.file = None;
        let _ = fs::remove_file(&self.old_path);
        if fs::rename(&self.path, &self.old_path).is_err() {
            // Fallback: keep logging to the existing file rather than losing
            // messages because rotation failed.
            self.file = OpenOptions::new().create(true).append(true).open(&self.path).ok();
            self.bytes = 0;
            return;
        }
        self.file = OpenOptions::new().create(true).append(true).open(&self.path).ok();
        self.bytes = 0;
    }
}

impl Write for RotatingWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.file.is_none() {
            self.file = OpenOptions::new().create(true).append(true).open(&self.path).ok();
        }
        if self.bytes + buf.len() as u64 > MAX_LOG_BYTES {
            self.rotate();
        }
        match self.file.as_mut() {
            Some(file) => {
                let written = file.write(buf)?;
                self.bytes = self.bytes.saturating_add(written as u64);
                Ok(written)
            }
            None => Ok(buf.len()), // silently drop log data; never break the app
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self.file.as_mut() {
            Some(file) => file.flush(),
            None => Ok(()),
        }
    }
}

pub struct LogWriter {
    inner: Arc<Mutex<RotatingWriter>>,
}

impl LogWriter {
    pub fn new() -> Self {
        Self { inner: Arc::new(Mutex::new(RotatingWriter::new())) }
    }
}

pub struct Guard<'a>(MutexGuard<'a, RotatingWriter>);

impl Write for Guard<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.write(buf)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

impl<'a> MakeWriter<'a> for LogWriter {
    type Writer = Guard<'a>;

    fn make_writer(&'a self) -> Self::Writer {
        let guard = self.inner.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        Guard(guard)
    }
}

pub fn init_tracing() {
    let writer = LogWriter::new();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(writer)
        .with_target(false)
        .with_thread_ids(false)
        .with_thread_names(false)
        .without_time()
        .finish();
    let _ = tracing::subscriber::set_global_default(subscriber);
}

/// Log to both the rotating file and the GUI buffer.
pub fn log(buffer: &Arc<Mutex<LogBuffer>>, level: Level, text: impl Into<String>) {
    let text = text.into();
    match level {
        Level::Info => tracing::info!(message = %text),
        Level::Warn => tracing::warn!(message = %text),
        Level::Error => tracing::error!(message = %text),
        Level::Chat => tracing::info!(message = %text),
    }
    if let Ok(mut buf) = buffer.lock() {
        buf.push(level, text);
    }
}
