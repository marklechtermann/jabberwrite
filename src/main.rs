// Prevents an additional console window on Windows in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod audio;
mod autostart;
mod config;
mod cue;
mod dictionary;
mod endpoint;
mod history;
mod hotkey;
mod keys;
mod live;
mod overlay;
mod paste;
mod permissions;
mod segment;
mod session;
mod single_instance;
mod sound;
mod stt;
mod ui;
mod update;

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use app::{App, Paths};
use keys::Shortcut;

pub const VERSION: &str = env!("JABBERWRITE_VERSION");
pub const REPO_URL: &str = "https://github.com/marklechtermann/jabberwrite";
/// Also the bundle identifier on macOS.
pub const APP_ID: &str = "io.github.marklechtermann.jabberwrite";

fn paths() -> Paths {
    let base = directories::BaseDirs::new().expect("no home directory");
    let data = base.data_local_dir().join("jabberwrite");
    Paths {
        config: base.config_dir().join("jabberwrite").join("config.json"),
        logs: data.join("logs"),
        models: data.join("models"),
        history: data.join("history.jsonl"),
        portal_token: data.join("portal-token"),
        data,
    }
}

/// The file to start for another Jabberwrite: an AppImage's own executable
/// lies in a mount that disappears when we quit.
pub fn own_executable() -> Result<PathBuf, String> {
    if cfg!(target_os = "linux") {
        if let Some(path) = std::env::var_os("APPIMAGE") {
            return Ok(path.into());
        }
    }
    let exe = std::env::current_exe().map_err(|e| format!("cannot find own executable: {e}"))?;
    if cfg!(target_os = "macos") {
        return exe.canonicalize().map_err(|e| e.to_string());
    }
    Ok(exe)
}

fn init_logging(dir: &std::path::Path) {
    use tracing_subscriber::EnvFilter;
    // tracing-appender prunes old logs before creating the directory, which
    // prints a spurious "No such file or directory" on first start.
    let _ = std::fs::create_dir_all(dir);
    let appender = tracing_appender::rolling::Builder::new()
        .rotation(tracing_appender::rolling::Rotation::DAILY)
        .filename_prefix("jabberwrite")
        .filename_suffix("log")
        .max_log_files(7)
        .build(dir);
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("info,winit=error,zbus=error"));
    let builder = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_ansi(false);
    match appender {
        Ok(appender) => builder.with_writer(appender).init(),
        Err(e) => {
            builder.init();
            tracing::error!("cannot open log directory {}: {e}", dir.display());
        }
    }
}

fn main() -> ExitCode {
    let paths = paths();
    init_logging(&paths.logs);
    tracing::info!("jabberwrite {VERSION} starting");

    if !single_instance::acquire(&paths.data, ui::show_settings) {
        return ExitCode::SUCCESS;
    }
    match run(paths) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            tracing::error!("{e}");
            eprintln!("jabberwrite: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(paths: Paths) -> Result<(), slint::PlatformError> {
    let loaded = config::load(&paths.config);
    if let Some(e) = &loaded.error {
        tracing::error!("config: {e}");
    }
    let shortcut = Shortcut::parse(&loaded.config.shortcut).unwrap_or_else(|e| {
        tracing::error!("config: {e}; using default shortcut");
        Shortcut::parse(&config::Config::default().shortcut).unwrap()
    });
    let show_settings =
        loaded.error.is_some() || permissions::check().is_some_and(|p| !p.all_granted());

    let app = Arc::new(App::new(paths, loaded.config, loaded.error));
    ui::start(&app)?;
    overlay::start();

    let hotkey_app = app.clone();
    if let Err(e) = hotkey::start(shortcut, move || {
        let app = hotkey_app.clone();
        std::thread::spawn(move || app.toggle());
    }) {
        tracing::error!("{e}");
        app.set_status(&format!("Error: {e}"));
    }

    let loader = app.clone();
    std::thread::spawn(move || loader.load_model());

    if show_settings {
        ui::show_settings();
    }
    let result = ui::run();
    app.clear_history_if_configured();
    update::restart_if_installed();
    result
}
