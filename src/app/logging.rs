//! Minimal file logger. Release builds are GUI applications without a console,
//! so diagnostics go to `<state directory>/logs/codex-switch-YYYY-MM-DD.log`
//! (`%LOCALAPPDATA%\Codex Switch\logs` on Windows) instead of stderr.
//!
//! * One file per calendar day (local time); files older than [`RETAINED_DAYS`]
//!   are deleted when the logger opens.
//! * A single day that exceeds [`MAX_FILE_BYTES`] spills into `.1.log`, `.2.log`.
//! * `CODEX_SWITCH_LOG=debug|info|warn|error|off` selects the level (default `info`).
//! * `CODEX_SWITCH_LOG_DIR` overrides the directory (used by tests).
//!
//! Logging never fails an operation, so write errors are dropped.
use std::{
    fs::{self, File, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::{
        LazyLock, Mutex, OnceLock,
        atomic::{AtomicU8, Ordering},
    },
};

use chrono::NaiveDate;

const MAX_FILE_BYTES: u64 = 1024 * 1024;
const SPILLS_PER_DAY: usize = 2;
/// Days of logs kept besides today's.
pub(crate) const RETAINED_DAYS: i64 = 10;
const FILE_PREFIX: &str = "codex-switch-";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Level {
    Off = 0,
    Error = 1,
    Warn = 2,
    Info = 3,
    Debug = 4,
}

impl Level {
    fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "off" | "none" => Some(Self::Off),
            "error" => Some(Self::Error),
            "warn" | "warning" => Some(Self::Warn),
            "info" => Some(Self::Info),
            "debug" | "trace" => Some(Self::Debug),
            _ => None,
        }
    }
    fn label(self) -> &'static str {
        match self {
            Self::Off => "OFF",
            Self::Error => "ERROR",
            Self::Warn => "WARN",
            Self::Info => "INFO",
            Self::Debug => "DEBUG",
        }
    }
}

static LEVEL: AtomicU8 = AtomicU8::new(Level::Info as u8);
/// The open file and the day it belongs to; reopened when the day changes.
static FILE: LazyLock<Mutex<Option<(File, NaiveDate)>>> = LazyLock::new(|| Mutex::new(None));
static DIRECTORY: OnceLock<Option<PathBuf>> = OnceLock::new();

/// Opens today's log file. Safe to call more than once; the first call wins.
pub(crate) fn init() {
    let level = std::env::var("CODEX_SWITCH_LOG")
        .ok()
        .and_then(|value| Level::parse(&value))
        .unwrap_or(Level::Info);
    LEVEL.store(level as u8, Ordering::Relaxed);
    if level == Level::Off {
        return;
    }
    let directory = std::env::var_os("CODEX_SWITCH_LOG_DIR")
        .map(PathBuf::from)
        .or_else(|| {
            crate::app::single_instance::state_directory()
                .ok()
                .map(|directory| directory.join("logs"))
        });
    let _ = DIRECTORY.set(directory);
    let today = chrono::Local::now().date_naive();
    if let Some(directory) = DIRECTORY.get().and_then(|directory| directory.as_deref()) {
        prune(directory, today);
    }
    open(today);
}

/// The directory holding the log files, when logging is enabled.
pub(crate) fn directory() -> Option<&'static Path> {
    DIRECTORY.get().and_then(|directory| directory.as_deref())
}

/// The file a user should look at first: today's, else the newest retained one.
pub(crate) fn latest_file() -> Option<PathBuf> {
    let directory = directory()?;
    let today = file_name(chrono::Local::now().date_naive(), 0);
    let mut newest: Option<(NaiveDate, PathBuf)> = None;
    for entry in fs::read_dir(directory).ok()? {
        let Ok(entry) = entry else {
            continue;
        };
        let path = entry.path();
        let Some(date) = date_of(&path) else {
            continue;
        };
        if newest.as_ref().is_none_or(|(previous, _)| date > *previous) {
            newest = Some((date, path.clone()));
        }
        if path.file_name().and_then(|name| name.to_str()) == Some(today.as_str()) {
            return Some(path);
        }
    }
    newest.map(|(_, path)| path)
}

fn file_name(date: NaiveDate, spill: usize) -> String {
    if spill == 0 {
        format!("{FILE_PREFIX}{}.log", date.format("%Y-%m-%d"))
    } else {
        format!("{FILE_PREFIX}{}.{spill}.log", date.format("%Y-%m-%d"))
    }
}

/// `codex-switch-2026-12-07.log` or `codex-switch-2026-12-07.1.log` -> date.
fn date_of(path: &Path) -> Option<NaiveDate> {
    let name = path.file_name()?.to_str()?;
    let rest = name.strip_prefix(FILE_PREFIX)?;
    let (date, suffix) = rest.split_once('.')?;
    if !(suffix == "log" || suffix.ends_with(".log")) {
        return None;
    }
    NaiveDate::parse_from_str(date, "%Y-%m-%d").ok()
}

fn prune(directory: &Path, today: NaiveDate) {
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if date_of(&path).is_some_and(|date| (today - date).num_days() > RETAINED_DAYS) {
            let _ = fs::remove_file(path);
        }
    }
}

fn open(date: NaiveDate) {
    let Some(directory) = DIRECTORY.get().and_then(|directory| directory.as_deref()) else {
        return;
    };
    let opened = (|| -> Option<(File, NaiveDate)> {
        fs::create_dir_all(directory).ok()?;
        let path = directory.join(file_name(date, 0));
        // A full day shifts aside (base -> .1 -> .2, oldest dropped) so the
        // newest lines always land in the plain date name.
        if fs::metadata(&path).is_ok_and(|meta| meta.len() >= MAX_FILE_BYTES) {
            let _ = fs::remove_file(directory.join(file_name(date, SPILLS_PER_DAY)));
            for index in (1..SPILLS_PER_DAY).rev() {
                let _ = fs::rename(
                    directory.join(file_name(date, index)),
                    directory.join(file_name(date, index + 1)),
                );
            }
            let _ = fs::rename(&path, directory.join(file_name(date, 1)));
        }
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .ok()?;
        Some((file, date))
    })();
    if let Ok(mut slot) = FILE.lock()
        && let Some(opened) = opened
    {
        *slot = Some(opened);
    }
}

pub(crate) fn log(level: Level, target: &str, message: std::fmt::Arguments<'_>) {
    if level > current_level() {
        return;
    }
    let now = chrono::Local::now();
    let line = format!(
        "{} [{}] {}: {}\n",
        now.format("%Y-%m-%d %H:%M:%S%.3f"),
        level.label(),
        target,
        message
    );
    let Ok(mut slot) = FILE.lock() else {
        return;
    };
    // Past midnight, or after the file outgrew its cap: start a new file.
    let stale = slot.as_mut().is_some_and(|(file, date)| {
        *date != now.date_naive()
            || file
                .metadata()
                .is_ok_and(|meta| meta.len() >= MAX_FILE_BYTES)
    });
    if stale {
        *slot = None;
        drop(slot);
        open(now.date_naive());
        let Ok(mut slot) = FILE.lock() else {
            return;
        };
        write(slot.as_mut(), line.as_bytes());
        return;
    }
    write(slot.as_mut(), line.as_bytes());
}

fn write(file: Option<&mut (File, NaiveDate)>, bytes: &[u8]) {
    if let Some((file, _)) = file {
        let _ = file.write_all(bytes);
        let _ = file.flush();
    }
}

fn current_level() -> Level {
    match LEVEL.load(Ordering::Relaxed) {
        0 => Level::Off,
        1 => Level::Error,
        2 => Level::Warn,
        4 => Level::Debug,
        _ => Level::Info,
    }
}

#[macro_export]
macro_rules! log_error {
    ($($arg:tt)*) => {
        $crate::app::logging::log($crate::app::logging::Level::Error, module_path!(), format_args!($($arg)*))
    };
}
#[macro_export]
macro_rules! log_warn {
    ($($arg:tt)*) => {
        $crate::app::logging::log($crate::app::logging::Level::Warn, module_path!(), format_args!($($arg)*))
    };
}
#[macro_export]
macro_rules! log_info {
    ($($arg:tt)*) => {
        $crate::app::logging::log($crate::app::logging::Level::Info, module_path!(), format_args!($($arg)*))
    };
}
#[macro_export]
macro_rules! log_debug {
    ($($arg:tt)*) => {
        $crate::app::logging::log($crate::app::logging::Level::Debug, module_path!(), format_args!($($arg)*))
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temporary_directory() -> PathBuf {
        let directory = std::env::temp_dir().join(format!(
            "codex-switch-log-{}-{}",
            std::process::id(),
            chrono::Local::now()
                .timestamp_nanos_opt()
                .unwrap_or_default()
        ));
        let _ = fs::create_dir_all(&directory);
        directory
    }

    #[test]
    fn levels_parse_case_insensitively_and_unknown_values_fall_back_to_info() {
        assert_eq!(Level::parse("DEBUG"), Some(Level::Debug));
        assert_eq!(Level::parse(" warning "), Some(Level::Warn));
        assert_eq!(Level::parse("OFF"), Some(Level::Off));
        assert_eq!(Level::parse("verbose"), None);
        assert!(Level::Warn > Level::Error);
    }

    #[test]
    fn log_files_are_named_by_day_and_old_days_are_pruned() {
        let directory = temporary_directory();
        let today = NaiveDate::from_ymd_opt(2026, 12, 7).unwrap();
        assert_eq!(file_name(today, 0), "codex-switch-2026-12-07.log");
        assert_eq!(file_name(today, 2), "codex-switch-2026-12-07.2.log");
        assert_eq!(
            date_of(Path::new("codex-switch-2026-12-07.1.log")),
            Some(today)
        );
        assert_eq!(date_of(Path::new("codex-switch-2026-12-07.log.bak")), None);
        assert_eq!(date_of(Path::new("instance.lock")), None);

        for name in [
            file_name(today, 0),
            file_name(today - chrono::Duration::days(RETAINED_DAYS), 0),
            file_name(today - chrono::Duration::days(RETAINED_DAYS + 1), 0),
            file_name(today - chrono::Duration::days(400), 1),
            "instance.lock".to_owned(),
        ] {
            fs::write(directory.join(name), "x").unwrap();
        }
        prune(&directory, today);
        let remaining: Vec<String> = std::fs::read_dir(&directory)
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        assert!(remaining.contains(&file_name(today, 0)));
        assert!(remaining.contains(&file_name(today - chrono::Duration::days(RETAINED_DAYS), 0)));
        assert!(!remaining.contains(&file_name(
            today - chrono::Duration::days(RETAINED_DAYS + 1),
            0
        )));
        assert!(!remaining.contains(&file_name(today - chrono::Duration::days(400), 1)));
        assert!(remaining.contains(&"instance.lock".to_owned()));
        let _ = fs::remove_dir_all(&directory);
    }
}
