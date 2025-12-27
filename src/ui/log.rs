use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Instant;

#[derive(Debug, Clone)]
pub enum LogLevel {
    Info,
    Warning,
    Error,
}

impl LogLevel {
    pub fn prefix(&self) -> &'static str {
        match self {
            LogLevel::Info => "Info:",
            LogLevel::Warning => "Warning:",
            LogLevel::Error => "Error:",
        }
    }
}

#[derive(Debug, Clone)]
pub struct LogEntry {
    pub timestamp: Instant,
    pub level: LogLevel,
    pub message: String,
}

impl LogEntry {
    pub fn new(level: LogLevel, message: String) -> Self {
        Self {
            timestamp: Instant::now(),
            level,
            message,
        }
    }

    pub fn formatted(&self, now: Instant) -> String {
        let elapsed = now.duration_since(self.timestamp);
        let total_seconds = elapsed.as_secs();
        let minutes = total_seconds / 60;
        let seconds = total_seconds % 60;

        format!(
            "[-{:02}:{:02}] {} {}",
            minutes,
            seconds,
            self.level.prefix(),
            self.message
        )
    }
}

#[derive(Debug)]
pub struct LogBuffer {
    entries: VecDeque<LogEntry>,
    max_entries: usize,
}

impl LogBuffer {
    pub fn new() -> Self {
        Self {
            entries: VecDeque::new(),
            max_entries: 1000,
        }
    }

    pub fn with_capacity(max_entries: usize) -> Self {
        Self {
            entries: VecDeque::with_capacity(max_entries),
            max_entries,
        }
    }

    pub fn push(&mut self, level: LogLevel, message: String) {
        let entry = LogEntry::new(level, message);
        self.entries.push_back(entry);

        if self.entries.len() > self.max_entries {
            self.entries.pop_front();
        }
    }

    pub fn info<S: Into<String>>(&mut self, message: S) {
        self.push(LogLevel::Info, message.into());
    }

    pub fn warning<S: Into<String>>(&mut self, message: S) {
        self.push(LogLevel::Warning, message.into());
    }

    pub fn error<S: Into<String>>(&mut self, message: S) {
        self.push(LogLevel::Error, message.into());
    }

    pub fn get_recent(&self, count: usize) -> Vec<String> {
        let now = Instant::now();
        self.entries
            .iter()
            .rev()
            .take(count)
            .map(|entry| entry.formatted(now))
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }
}

impl Default for LogBuffer {
    fn default() -> Self {
        Self::new()
    }
}

use std::sync::OnceLock;

static GLOBAL_LOG_BUFFER: OnceLock<Arc<Mutex<LogBuffer>>> = OnceLock::new();

pub fn set_global_log_buffer(buffer: Arc<Mutex<LogBuffer>>) {
    GLOBAL_LOG_BUFFER.set(buffer).ok();
}

pub fn log_info<S: Into<String>>(message: S) {
    if let Some(buffer) = GLOBAL_LOG_BUFFER.get() {
        buffer.lock().unwrap().info(message);
    }
}

pub fn log_warning<S: Into<String>>(message: S) {
    if let Some(buffer) = GLOBAL_LOG_BUFFER.get() {
        buffer.lock().unwrap().warning(message);
    }
}

pub fn log_error<S: Into<String>>(message: S) {
    if let Some(buffer) = GLOBAL_LOG_BUFFER.get() {
        buffer.lock().unwrap().error(message);
    }
}
