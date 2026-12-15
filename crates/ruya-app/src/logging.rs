//! Log file and panic hook. Logs stay on this machine: `%LOCALAPPDATA%\Ruya\logs\ruya.<date>.log`,
//! one file a day, the last 7 kept. No network sink, ever.

use std::path::PathBuf;

use tracing_appender::non_blocking::WorkerGuard;
use tracing_appender::rolling::{RollingFileAppender, Rotation};
use tracing_subscriber::EnvFilter;
use tracing_subscriber::fmt::writer::MakeWriterExt as _;

pub fn log_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join("Ruya").join("logs")
}

/// Starts logging to the file (and stderr in debug builds). Keep the guard alive until exit:
/// dropping it flushes the file.
pub fn init() -> Option<WorkerGuard> {
    let dir = log_dir();
    let appender = RollingFileAppender::builder()
        .rotation(Rotation::DAILY)
        .filename_prefix("ruya")
        .filename_suffix("log")
        .max_log_files(7)
        .build(&dir)
        .ok()?;
    let (file, guard) = tracing_appender::non_blocking(appender);
    let filter = EnvFilter::try_from_env("RUYA_LOG").unwrap_or_else(|_| EnvFilter::new("info"));
    let builder = tracing_subscriber::fmt().with_env_filter(filter).with_ansi(false).with_thread_names(true);
    if cfg!(debug_assertions) {
        builder.with_writer(file.and(std::io::stderr)).init();
    } else {
        builder.with_writer(file).init();
    }
    install_panic_hook();
    tracing::info!(version = env!("CARGO_PKG_VERSION"), dir = %dir.display(), "Ruya starting");
    Some(guard)
}

/// A panic is logged with its location and backtrace before the default hook runs.
fn install_panic_hook() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let backtrace = std::backtrace::Backtrace::force_capture();
        let thread = std::thread::current();
        tracing::error!(thread = thread.name().unwrap_or("?"), "panic: {info}\n{backtrace}");
        default(info);
    }));
}
