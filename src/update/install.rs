//! Installs a downloaded package, the way this copy of Jabberwrite was installed.

use std::path::{Path, PathBuf};

/// How this copy was installed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Format {
    /// Windows installer.
    #[cfg_attr(not(windows), allow(dead_code))]
    Nsis,
    /// macOS `.app` bundle.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    App,
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    AppImage,
    Deb,
    /// The Arch package (ADR 0010).
    Pacman,
}

impl Format {
    /// `None` for a copy that no package installed, e.g. from `cargo build`.
    pub fn detect() -> Option<Format> {
        #[cfg(windows)]
        return Some(Format::Nsis);
        #[cfg(target_os = "macos")]
        return bundle(&std::env::current_exe().ok()?).map(|_| Format::App);
        #[cfg(target_os = "linux")]
        {
            // An AppImage runs from its own mount and always updates itself.
            if std::env::var_os("APPIMAGE").is_some() {
                return Some(Format::AppImage);
            }
            read_format(&marker_path(&std::env::current_exe().ok()?)?)
        }
    }

    /// Names of the package in `latest.json`, best one first.
    pub fn targets(self) -> &'static [&'static str] {
        match self {
            Format::Nsis => &["windows-x86_64-nsis", "windows-x86_64"],
            Format::App => &["darwin-aarch64-app", "darwin-aarch64"],
            Format::AppImage => &["linux-x86_64-appimage", "linux-x86_64"],
            Format::Deb => &["linux-x86_64-deb"],
            Format::Pacman => &["linux-x86_64-pacman"],
        }
    }
}

/// A package ships this file next to the binary's prefix, e.g. `/usr/share/jabberwrite/package-format`
/// for `/usr/bin/jabberwrite` (ADR 0010).
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn marker_path(exe: &Path) -> Option<PathBuf> {
    Some(
        exe.parent()?
            .parent()?
            .join("share/jabberwrite/package-format"),
    )
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn read_format(marker: &Path) -> Option<Format> {
    match std::fs::read_to_string(marker).ok()?.trim() {
        "deb" => Some(Format::Deb),
        "pacman" => Some(Format::Pacman),
        other => {
            tracing::warn!("unknown package format {other:?} in {}", marker.display());
            None
        }
    }
}

/// The `.app` directory `exe` is in.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn bundle(exe: &Path) -> Option<&Path> {
    exe.ancestors()
        .find(|p| p.extension().is_some_and(|e| e == "app"))
}

/// Install `package`, whose signature has been checked. Afterwards the app has to restart; on
/// Windows it has to end, since the installer waits for that.
#[cfg(windows)]
pub fn run(_format: Format, package: &[u8], version: &str) -> Result<(), String> {
    let dir = std::env::temp_dir().join(format!("jabberwrite-update-{}", std::process::id()));
    let setup = dir.join(format!("jabberwrite-{version}-setup.exe"));
    std::fs::create_dir_all(&dir)
        .and_then(|()| std::fs::write(&setup, package))
        .map_err(|e| format!("Could not write {}: {e}", setup.display()))?;
    // Show only the progress, replace the installed version, and start it afterwards.
    std::process::Command::new(&setup)
        .args(["/P", "/UPDATE", "/R"])
        .spawn()
        .map_err(|e| format!("Could not start the installer: {e}"))?;
    Ok(())
}

#[cfg(target_os = "macos")]
pub fn run(_format: Format, package: &[u8], _version: &str) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let app = bundle(&exe).ok_or("not running from an app bundle")?;
    let name = app.file_name().ok_or("the app bundle has no name")?;
    let parent = app.parent().ok_or("the app bundle has no folder")?;

    // Next to the app if possible: moving only works within a volume.
    let (dir, writable) = match private_dir(parent) {
        Ok(dir) => (dir, true),
        Err(_) => (private_dir(&std::env::temp_dir())?, false),
    };
    let result = unpack(package, &dir).and_then(|new| {
        let old = dir.join("previous").join(name);
        if writable {
            swap(app, &new, &old)
        } else {
            swap_as_admin(app, &new)
        }
    });
    let _ = std::fs::remove_dir_all(&dir);
    if result.is_ok() {
        // Makes Finder and the Dock notice the change.
        let _ = std::process::Command::new("touch").arg(app).status();
    }
    result
}

/// Unpack the `.tar.gz` and return the `.app` in it.
#[cfg(target_os = "macos")]
fn unpack(package: &[u8], dir: &Path) -> Result<PathBuf, String> {
    let archive = dir.join("update.tar.gz");
    let target = dir.join("new");
    std::fs::create_dir(&target)
        .and_then(|()| std::fs::create_dir(dir.join("previous")))
        .and_then(|()| std::fs::write(&archive, package))
        .map_err(|e| format!("Could not write the update: {e}"))?;
    let status = std::process::Command::new("/usr/bin/tar")
        .arg("-xzf")
        .arg(&archive)
        .arg("-C")
        .arg(&target)
        .status()
        .map_err(|e| format!("Could not run tar: {e}"))?;
    if !status.success() {
        return Err(format!("Could not unpack the update ({status})."));
    }
    std::fs::read_dir(&target)
        .map_err(|e| e.to_string())?
        .flatten()
        .map(|entry| entry.path())
        .find(|p| p.extension().is_some_and(|e| e == "app"))
        .ok_or("The update contains no app.".into())
}

/// Put `new` where `app` is; `app` is moved to `old` and back if that fails.
#[cfg(target_os = "macos")]
fn swap(app: &Path, new: &Path, old: &Path) -> Result<(), String> {
    match std::fs::rename(app, old) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            return swap_as_admin(app, new);
        }
        Err(e) => return Err(format!("Could not replace the app: {e}")),
    }
    std::fs::rename(new, app).map_err(|e| {
        let _ = std::fs::rename(old, app);
        format!("Could not replace the app: {e}")
    })
}

#[cfg(target_os = "macos")]
fn swap_as_admin(app: &Path, new: &Path) -> Result<(), String> {
    // The paths are passed as arguments, so they need no quoting.
    const SCRIPT: &str = r#"on run {app, new}
set a to quoted form of app
set n to quoted form of new
set b to quoted form of (app & ".previous")
do shell script "rm -rf " & b & " && mv " & a & " " & b & " && { mv " & n & " " & a & " || { mv " & b & " " & a & "; exit 1; }; } && rm -rf " & b with administrator privileges
end run"#;
    let status = std::process::Command::new("/usr/bin/osascript")
        .args(["-e", SCRIPT])
        .arg(app)
        .arg(new)
        .status()
        .map_err(|e| format!("Could not run osascript: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err("Installing the update needs administrator rights, which were not granted.".into())
    }
}

#[cfg(target_os = "linux")]
pub fn run(format: Format, package: &[u8], version: &str) -> Result<(), String> {
    match format {
        Format::AppImage => {
            let path = std::env::var_os("APPIMAGE").ok_or("APPIMAGE is not set")?;
            replace_appimage(Path::new(&path), package)
        }
        Format::Deb => {
            let name = format!("jabberwrite_{version}_amd64.deb");
            install_as_root(package, &name, &["dpkg", "-i"])
        }
        Format::Pacman => {
            let name = format!("jabberwrite-{version}-x86_64.pkg.tar.zst");
            install_as_root(package, &name, &["pacman", "-U", "--noconfirm"])
        }
        Format::Nsis | Format::App => Err("not a Linux package".into()),
    }
}

/// Replace the running AppImage. The running process keeps the old file open.
#[cfg(target_os = "linux")]
fn replace_appimage(path: &Path, package: &[u8]) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;

    if !package.starts_with(b"\x7fELF") {
        return Err("The update is not an AppImage.".into());
    }
    // A link would otherwise be replaced instead of its target.
    let path = path
        .canonicalize()
        .map_err(|e| format!("{}: {e}", path.display()))?;
    // Written next to it, then renamed, so the AppImage is complete at any time.
    let new = path.with_extension("AppImage.new");
    let result = std::fs::write(&new, package)
        .and_then(|()| {
            let mode = std::fs::metadata(&path)?.permissions().mode();
            std::fs::set_permissions(&new, std::fs::Permissions::from_mode(mode | 0o100))
        })
        .and_then(|()| std::fs::rename(&new, &path));
    result.map_err(|e| {
        let _ = std::fs::remove_file(&new);
        format!("Could not replace {}: {e}", path.display())
    })
}

/// Hand the package to the system's package manager through `pkexec`.
#[cfg(target_os = "linux")]
fn install_as_root(package: &[u8], name: &str, command: &[&str]) -> Result<(), String> {
    let dir = private_dir(&std::env::temp_dir())?;
    let path = dir.join(name);
    let result = std::fs::write(&path, package)
        .map_err(|e| format!("Could not write {}: {e}", path.display()))
        .and_then(|()| pkexec(command, &path));
    let _ = std::fs::remove_dir_all(&dir);
    result
}

#[cfg(target_os = "linux")]
fn pkexec(command: &[&str], package: &Path) -> Result<(), String> {
    let status = std::process::Command::new("pkexec")
        .args(command)
        .arg(package)
        .status()
        .map_err(|e| format!("Could not run pkexec: {e}"))?;
    match status.code() {
        Some(0) => Ok(()),
        // pkexec: 126 = authentication dismissed, 127 = not authorized or no polkit agent.
        Some(126) | Some(127) => {
            Err("Installing the update needs administrator rights, which were not granted.".into())
        }
        _ => Err(format!(
            "{} could not install the update ({status}).",
            command[0]
        )),
    }
}

/// A fresh directory only we can write to: root may install what lies there.
#[cfg(unix)]
fn private_dir(parent: &Path) -> Result<PathBuf, String> {
    use std::os::unix::fs::DirBuilderExt;

    let dir = parent.join(format!(".jabberwrite-update-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&dir)
        .map_err(|e| format!("Could not create {}: {e}", dir.display()))?;
    Ok(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marker_sits_under_the_install_prefix() {
        assert_eq!(
            marker_path(Path::new("/usr/bin/jabberwrite")),
            Some(PathBuf::from("/usr/share/jabberwrite/package-format"))
        );
        assert_eq!(
            marker_path(Path::new("/usr/local/bin/jabberwrite")),
            Some(PathBuf::from("/usr/local/share/jabberwrite/package-format"))
        );
    }

    #[test]
    fn format_comes_from_the_marker() {
        let dir =
            std::env::temp_dir().join(format!("jabberwrite-format-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let marker = dir.join("package-format");

        assert_eq!(read_format(&marker), None);
        std::fs::write(&marker, "pacman\n").unwrap();
        assert_eq!(read_format(&marker), Some(Format::Pacman));
        std::fs::write(&marker, "deb\n").unwrap();
        assert_eq!(read_format(&marker), Some(Format::Deb));
        std::fs::write(&marker, "rpm\n").unwrap();
        assert_eq!(read_format(&marker), None);

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn bundle_is_found_from_the_executable() {
        let exe = Path::new("/Applications/Jabberwrite.app/Contents/MacOS/jabberwrite");
        assert_eq!(
            bundle(exe),
            Some(Path::new("/Applications/Jabberwrite.app"))
        );
        assert_eq!(bundle(Path::new("/usr/bin/jabberwrite")), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn appimage_is_replaced_through_a_link() {
        use std::os::unix::fs::PermissionsExt;

        let dir = private_dir(&std::env::temp_dir()).unwrap();
        let (file, link) = (dir.join("Jabberwrite.AppImage"), dir.join("link"));
        std::fs::write(&file, "old").unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::os::unix::fs::symlink(&file, &link).unwrap();

        assert!(replace_appimage(&link, b"<html>not found</html>").is_err());
        assert_eq!(std::fs::read(&file).unwrap(), b"old");
        replace_appimage(&link, b"\x7fELF new").unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"\x7fELF new");
        let mode = std::fs::metadata(&file).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o755);
        assert!(link.symlink_metadata().unwrap().is_symlink());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
