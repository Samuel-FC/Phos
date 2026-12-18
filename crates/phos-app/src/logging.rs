//! Logging and crash reports.
//!
//! - Everything logged with `tracing` (and with `log`, which wgpu and winit use)
//!   goes to a daily log file in `~/Library/Logs/Phos/`. The last
//!   [`KEPT_LOG_FILES`] days are kept. Debug builds also log to stderr.
//! - A panic, on any thread, writes a crash report with a backtrace to
//!   `crash-<UTC time>.log` in the same folder, then logs it.
//! - An error that stops the app (returned from `main`) gets a crash report too.
//!
//! Log lines carry UTC timestamps (RFC 3339): local time is not reliably
//! available once threads are running.
//!
//! The filter defaults to `info` for Phos and `warn` for noisy GPU crates.
//! Override it with `PHOS_LOG`, e.g. `PHOS_LOG=debug` or
//! `PHOS_LOG=info,Phos=trace` (the app crate logs as `Phos`, its binary name).

use std::backtrace::Backtrace;
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context as _, Result};
use tracing_appender::non_blocking::WorkerGuard;
use tracing_appender::rolling::{RollingFileAppender, Rotation};
use tracing_subscriber::filter::Targets;
use tracing_subscriber::prelude::*;

/// How many daily log files are kept before the oldest is deleted.
pub(crate) const KEPT_LOG_FILES: usize = 14;

/// The default filter when `PHOS_LOG` is not set.
const DEFAULT_FILTER: &str = "info,wgpu_core=warn,wgpu_hal=warn,naga=warn";

/// Where the logs folder is, once [`init`] has run. Read by the panic hook.
static LOGS_DIR: OnceLock<PathBuf> = OnceLock::new();

/// The background log writer. Dropping it flushes the log file: see [`shutdown`].
static WORKER: Mutex<Option<WorkerGuard>> = Mutex::new(None);

/// The folder for logs and crash reports: `~/Library/Logs/Phos` on macOS.
pub(crate) fn logs_dir() -> PathBuf {
    let home = std::env::home_dir().unwrap_or_else(std::env::temp_dir);
    if cfg!(target_os = "macos") {
        home.join("Library/Logs/Phos")
    } else {
        home.join(".local/state/phos/logs")
    }
}

/// Starts logging to the log folder and installs the panic hook.
///
/// Call once, first thing in `main`, and call [`shutdown`] before the process
/// ends. If the log folder cannot be created the error is returned and the app
/// can still run without file logs.
pub(crate) fn init() -> Result<()> {
    install_panic_hook();

    let dir = logs_dir();
    std::fs::create_dir_all(&dir)
        .with_context(|| format!("could not create the logs folder {}", dir.display()))?;
    // Ignored if already set: only the first folder is used for crash reports.
    let _ = LOGS_DIR.set(dir.clone());

    let appender = RollingFileAppender::builder()
        .rotation(Rotation::DAILY)
        .filename_prefix("Phos")
        .filename_suffix("log")
        .max_log_files(KEPT_LOG_FILES)
        .build(&dir)
        .context("could not open the log file")?;
    // A background thread writes the file, so logging never blocks the
    // render or output threads on disk I/O.
    let (writer, worker) = tracing_appender::non_blocking(appender);

    let filter: Targets = std::env::var("PHOS_LOG")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or_else(|| {
            DEFAULT_FILTER
                .parse()
                .expect("DEFAULT_FILTER is a valid filter")
        });

    let file_layer = tracing_subscriber::fmt::layer()
        .with_writer(writer)
        .with_ansi(false)
        .with_thread_names(true);
    let stderr_layer = cfg!(debug_assertions)
        .then(|| tracing_subscriber::fmt::layer().with_writer(std::io::stderr));

    tracing_subscriber::registry()
        .with(file_layer)
        .with(stderr_layer)
        .with(filter)
        .try_init()
        .context("a logger was already installed")?;

    tracing::info!(
        version = phos_core::VERSION,
        os = std::env::consts::OS,
        arch = std::env::consts::ARCH,
        exe = %std::env::current_exe().unwrap_or_default().display(),
        "Phos started"
    );
    if let Ok(mut slot) = WORKER.lock() {
        *slot = Some(worker);
    }
    Ok(())
}

/// Flushes and closes the log file. Safe to call more than once.
///
/// Call it on every way out: at the end of `main`, and when AppKit terminates
/// the app (Quit from the Dock), which ends the process without returning
/// from the event loop.
pub(crate) fn shutdown() {
    tracing::info!("Phos quit");
    let worker = WORKER.lock().ok().and_then(|mut slot| slot.take());
    drop(worker);
}

/// Writes a crash report for an error that stopped the app, and logs it.
pub(crate) fn report_fatal_error(error: &anyhow::Error) {
    tracing::error!("Phos stopped because of an error: {error:#}");
    let mut details = format!("Phos stopped because of an error.\n\nError: {error:#}\n");
    let backtrace = error.backtrace();
    if backtrace.status() == std::backtrace::BacktraceStatus::Captured {
        let _ = write!(details, "\nBacktrace:\n{backtrace}\n");
    }
    write_crash_report(&details);
}

/// Logs a panic and writes a crash report, then runs the default hook (which
/// prints the panic to stderr).
fn install_panic_hook() {
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current();
        let thread = thread.name().unwrap_or("<unnamed>");
        let message = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| (*s).to_owned())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "<no message>".to_owned());
        let location = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_default();

        tracing::error!(thread, location, "panic: {message}");
        let backtrace = Backtrace::force_capture();
        write_crash_report(&format!(
            "Phos panicked.\n\nThread: {thread}\nLocation: {location}\nMessage: {message}\n\nBacktrace:\n{backtrace}\n"
        ));
        default_hook(info);
    }));
}

/// Writes a crash report into the logs folder. Errors are printed to stderr:
/// there is nowhere else left to report them.
fn write_crash_report(details: &str) {
    let dir = LOGS_DIR.get().cloned().unwrap_or_else(logs_dir);
    match write_crash_report_in(&dir, details) {
        Ok(path) => eprintln!("Phos: crash report written to {}", path.display()),
        Err(err) => eprintln!(
            "Phos: could not write a crash report in {}: {err}",
            dir.display()
        ),
    }
}

/// Writes `crash-<UTC time>.log` in `dir`, with build details and `details`.
fn write_crash_report_in(dir: &Path, details: &str) -> std::io::Result<PathBuf> {
    let now = file_timestamp(SystemTime::now());
    let path = dir.join(format!("crash-{now}.log"));
    let report = format!(
        "Phos {version} ({os}/{arch})\nTime (UTC): {now}\nExecutable: {exe}\n\n{details}",
        version = phos_core::VERSION,
        os = std::env::consts::OS,
        arch = std::env::consts::ARCH,
        exe = std::env::current_exe().unwrap_or_default().display(),
    );
    std::fs::create_dir_all(dir)?;
    let mut file = std::fs::File::create(&path)?;
    file.write_all(report.as_bytes())?;
    file.sync_all()?;
    Ok(path)
}

/// `YYYY-MM-DDTHHMMSSZ` in UTC: sortable, and valid in file names.
fn file_timestamp(time: SystemTime) -> String {
    let secs = time
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let days = i64::try_from(secs / 86_400).unwrap_or(0);
    let rem = secs % 86_400;
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}{:02}{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

/// Converts days since 1970-01-01 to a (year, month, day) date in the
/// proleptic Gregorian calendar (Howard Hinnant's `civil_from_days`).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097); // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365; // [0, 399]
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let day = doy - (153 * mp + 2) / 5 + 1; // [1, 31]
    let month = if mp < 10 { mp + 3 } else { mp - 9 }; // [1, 12]
    let year = yoe + era * 400 + i64::from(month <= 2);
    // Both are in range by construction, see the comments above.
    (year, month as u32, day as u32)
}

/// Opens a folder in the file manager (Finder on macOS).
pub(crate) fn reveal_in_file_manager(dir: &Path) {
    let opener = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    if let Err(err) = std::process::Command::new(opener).arg(dir).spawn() {
        tracing::warn!("could not open {}: {err}", dir.display());
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, UNIX_EPOCH};

    use super::*;

    #[test]
    fn timestamps_are_utc_and_file_name_safe() {
        assert_eq!(file_timestamp(UNIX_EPOCH), "1970-01-01T000000Z");
        // 2026-12-12 07:54:49 UTC
        let t = UNIX_EPOCH + Duration::from_secs(1_797_062_089);
        assert_eq!(file_timestamp(t), "2026-12-12T075449Z");
        // A leap day.
        let t = UNIX_EPOCH + Duration::from_secs(951_782_400);
        assert_eq!(file_timestamp(t), "2000-02-29T000000Z");
    }

    #[test]
    fn crash_reports_carry_the_version_and_details() {
        let dir = std::env::temp_dir().join(format!("phos-crash-test-{}", std::process::id()));
        let path = write_crash_report_in(&dir, "Message: boom").unwrap();
        let report = std::fs::read_to_string(&path).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(
            path.file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("crash-")
        );
        assert!(report.starts_with(&format!("Phos {}", phos_core::VERSION)));
        assert!(report.ends_with("Message: boom"));
    }

    #[test]
    fn the_default_filter_parses() {
        assert!(DEFAULT_FILTER.parse::<Targets>().is_ok());
    }

    #[test]
    fn logs_go_to_library_logs_on_macos() {
        if cfg!(target_os = "macos") {
            assert!(logs_dir().ends_with("Library/Logs/Phos"));
        }
    }
}
