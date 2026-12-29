//! Start at login. The operating system's entry is the single source of truth
//! (not stored in config.json).

use auto_launch::{AutoLaunch, AutoLaunchBuilder};

/// Names the entry: `~/.config/autostart/Jabberwrite.desktop`, the `Run`
/// registry value on Windows, `~/Library/LaunchAgents/Jabberwrite.plist`.
const NAME: &str = "Jabberwrite";

fn launcher() -> Result<AutoLaunch, String> {
    let exe = crate::own_executable()?;
    AutoLaunchBuilder::new()
        .set_app_name(NAME)
        .set_app_path(&exe.display().to_string())
        .build()
        .map_err(|e| e.to_string())
}

pub fn enabled() -> Result<bool, String> {
    launcher()?.is_enabled().map_err(|e| e.to_string())
}

pub fn set(enabled: bool) -> Result<(), String> {
    launcher()
        .and_then(|l| {
            let result = if enabled { l.enable() } else { l.disable() };
            result.map_err(|e| e.to_string())
        })
        .map_err(|e| {
            tracing::error!("autostart: {e}");
            format!("Cannot change autostart: {e}")
        })
}
