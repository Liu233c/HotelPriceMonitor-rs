use chrono::Local;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum LogLevel {
    Debug = 0,
    Info = 1,
    Warn = 2,
    Error = 3,
    None = 4,
}

impl LogLevel {
    pub fn from_str_norm(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "debug" => Self::Debug,
            "warn" | "warning" => Self::Warn,
            "error" => Self::Error,
            "none" | "off" => Self::None,
            _ => Self::Info,
        }
    }
}

struct LoggerState {
    level: LogLevel,
    path: Option<PathBuf>,
}

static STATE: Mutex<LoggerState> = Mutex::new(LoggerState {
    level: LogLevel::Info,
    path: None,
});

pub fn logs_dir() -> PathBuf {
    crate::core::app_data_dir().join("Logs")
}

pub fn init(min_level: &str) {
    let dir = logs_dir();
    let _ = fs::create_dir_all(&dir);
    let stamp = Local::now().format("%Y%m%d-%H%M%S");
    let path = dir.join(format!("app_rust_{stamp}.log"));
    if let Ok(mut g) = STATE.lock() {
        g.level = LogLevel::from_str_norm(min_level);
        g.path = Some(path);
    }
    info("Rust HotelPriceMonitor session started.");
}

pub fn set_level(min_level: &str) {
    if let Ok(mut g) = STATE.lock() {
        g.level = LogLevel::from_str_norm(min_level);
    }
}

pub fn debug(msg: &str) {
    write_line(LogLevel::Debug, "DEBUG", msg);
}
pub fn info(msg: &str) {
    write_line(LogLevel::Info, "INFO", msg);
}
pub fn warn(msg: &str) {
    write_line(LogLevel::Warn, "WARN", msg);
}
pub fn error(msg: &str) {
    write_line(LogLevel::Error, "ERROR", msg);
}

fn write_line(lvl: LogLevel, tag: &str, msg: &str) {
    let Ok(g) = STATE.lock() else { return };
    if lvl < g.level || g.level == LogLevel::None {
        return;
    }
    let Some(path) = &g.path else { return };
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let ts = Local::now().format("%Y-%m-%d %H:%M:%S%.3f %:z");
        let _ = writeln!(file, "{ts} [{tag}] {msg}");
    }
}
