//! In-app updates from GitHub Releases (ADR 0005, 0019). Checks only run on request, never in the
//! background.

mod install;
mod release;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use crate::app::App;
use crate::ui;
use install::Format;
use release::Release;

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Status {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Available {
        version: String,
    },
    Installing,
    Error {
        message: String,
    },
}

#[derive(Default)]
pub struct State {
    status: Mutex<Status>,
    pending: Mutex<Option<Release>>,
}

impl State {
    pub fn status(&self) -> Status {
        self.status.lock().unwrap().clone()
    }
}

fn set_status(app: &App, status: Status) {
    *app.update.status.lock().unwrap() = status.clone();
    ui::update_changed(status);
}

/// Dev builds report `…-dev+sha` and would see every release as an update.
fn is_dev_build() -> bool {
    crate::VERSION.contains("-dev")
}

/// Check GitHub for a newer release and publish the result as the update status. Blocks.
pub fn check(app: &App) -> Status {
    {
        // Don't start a second check or touch the state while an install runs.
        let mut status = app.update.status.lock().unwrap();
        if matches!(*status, Status::Checking | Status::Installing) {
            return status.clone();
        }
        *status = Status::Checking;
    }
    ui::update_changed(Status::Checking);

    let status = match find_update() {
        Ok(Some(release)) => {
            tracing::info!("update available: {}", release.version);
            let version = release.version.clone();
            *app.update.pending.lock().unwrap() = Some(release);
            Status::Available { version }
        }
        Ok(None) => {
            tracing::info!("no update available");
            *app.update.pending.lock().unwrap() = None;
            Status::UpToDate
        }
        Err(message) => {
            tracing::error!("update check failed: {message}");
            Status::Error { message }
        }
    };
    set_status(app, status.clone());
    status
}

fn find_update() -> Result<Option<Release>, String> {
    if is_dev_build() {
        return Err("Updates are only available in release builds.".into());
    }
    let format = Format::detect().ok_or_else(|| {
        format!(
            "This copy cannot update itself. Download the new version from {}/releases.",
            crate::REPO_URL
        )
    })?;
    release::newer_than(crate::VERSION, format.targets())
}

/// Download and install the pending update, then restart. Blocks.
pub fn install(app: &Arc<App>) -> Result<(), String> {
    let release = app
        .update
        .pending
        .lock()
        .unwrap()
        .clone()
        .ok_or("No update available. Check for updates first.")?;
    app.begin_update()?;
    set_status(app, Status::Installing);
    tracing::info!("installing update {}", release.version);

    let result = release
        .download(|percent| app.set_status(&format!("Downloading update {percent}%")))
        .and_then(|bytes| {
            app.set_status("Installing update");
            let format = Format::detect().ok_or("unknown package format")?;
            install::run(format, &bytes, &release.version)
        });
    match result {
        Ok(()) => {
            tracing::info!("update installed, restarting");
            RESTART.store(true, Ordering::SeqCst);
            ui::quit();
        }
        Err(message) => {
            tracing::error!("update failed: {message}");
            app.end_update();
            app.set_status("Update failed");
            set_status(
                app,
                Status::Error {
                    message: message.clone(),
                },
            );
            return Err(message);
        }
    }
    Ok(())
}

/// The app is ending because an update was installed.
static RESTART: AtomicBool = AtomicBool::new(false);

/// Start the new version if one was installed. Call right before this process ends. On Windows
/// the installer, which is already running, does it.
pub fn restart_if_installed() {
    if cfg!(windows) || !RESTART.load(Ordering::SeqCst) {
        return;
    }
    crate::single_instance::release();
    let started = crate::own_executable().and_then(|exe| {
        std::process::Command::new(&exe)
            .spawn()
            .map_err(|e| format!("cannot start {}: {e}", exe.display()))
    });
    if let Err(e) = started {
        tracing::error!("{e}");
    }
}

/// Tray flow: check, then ask in a message window. Blocks until the check is done.
pub fn check_with_messages(app: &Arc<App>) {
    match check(app) {
        Status::Available { version } => {
            let text = format!(
                "Jabberwrite {version} is available (you have {}).\n\nInstall it now? Jabberwrite will restart.",
                crate::VERSION
            );
            let app = app.clone();
            ui::ask(text, "Install", "Later", move || {
                std::thread::spawn(move || {
                    if let Err(e) = install(&app) {
                        ui::notify(format!("Update failed: {e}"));
                    }
                });
            });
        }
        Status::UpToDate => ui::notify(format!("Jabberwrite {} is up to date.", crate::VERSION)),
        Status::Error { message } => {
            ui::notify(format!("Could not check for updates: {message}"));
        }
        // A check or install is already running; the status shows its progress.
        Status::Idle | Status::Checking | Status::Installing => {}
    }
}
