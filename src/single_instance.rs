//! Only one Jabberwrite runs per user. Starting it again shows the settings of
//! the running one.
//!
//! The running instance holds a lock file, which the operating system releases
//! even after a crash. Later ones find it locked and send a wake-up: through a
//! Unix socket next to the lock file, or a named event on Windows.

use std::fs::{File, TryLockError};
use std::path::Path;
use std::sync::Mutex;

static LOCK: Mutex<Option<File>> = Mutex::new(None);

/// Returns `false` if another instance runs; it has then been asked to show
/// its settings. Otherwise `on_wake` runs whenever a later instance starts.
pub fn acquire(dir: &Path, on_wake: impl Fn() + Send + 'static) -> bool {
    let _ = std::fs::create_dir_all(dir);
    let path = dir.join("instance.lock");
    let file = match File::create(&path) {
        Ok(file) => file,
        Err(e) => {
            // Better two instances than none.
            tracing::error!("cannot create {}: {e}", path.display());
            return true;
        }
    };
    match file.try_lock() {
        Ok(()) => {
            *LOCK.lock().unwrap() = Some(file);
            if let Err(e) = platform::listen(dir, on_wake) {
                tracing::warn!("cannot listen for further starts: {e}");
            }
            true
        }
        Err(TryLockError::WouldBlock) => {
            tracing::info!("already running, showing its settings");
            if let Err(e) = platform::wake(dir) {
                tracing::error!("cannot reach the running instance: {e}");
            }
            false
        }
        Err(TryLockError::Error(e)) => {
            tracing::error!("cannot lock {}: {e}", path.display());
            true
        }
    }
}

/// Let another process take over, e.g. the updated version before a restart.
pub fn release() {
    LOCK.lock().unwrap().take();
}

#[cfg(unix)]
mod platform {
    use std::io;
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::Path;

    const SOCKET: &str = "instance.sock";

    pub fn listen(dir: &Path, on_wake: impl Fn() + Send + 'static) -> io::Result<()> {
        let path = dir.join(SOCKET);
        // Left over from an earlier run; we hold the lock, so nobody uses it.
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path)?;
        std::thread::Builder::new()
            .name("single-instance".into())
            .spawn(move || {
                for _ in listener.incoming().flatten() {
                    on_wake();
                }
            })?;
        Ok(())
    }

    pub fn wake(dir: &Path) -> io::Result<()> {
        UnixStream::connect(dir.join(SOCKET)).map(|_| ())
    }
}

#[cfg(windows)]
mod platform {
    use std::io;
    use std::path::Path;
    use std::ptr::null;

    use windows_sys::core::w;
    use windows_sys::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
    use windows_sys::Win32::System::Threading::{
        CreateEventW, OpenEventW, SetEvent, WaitForSingleObject, EVENT_MODIFY_STATE, INFINITE,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, ASFW_ANY};

    /// `Local\` limits the event to the user's session.
    const EVENT: windows_sys::core::PCWSTR =
        w!("Local\\io.github.marklechtermann.jabberwrite.show");

    pub fn listen(_dir: &Path, on_wake: impl Fn() + Send + 'static) -> io::Result<()> {
        // Auto-reset, so every wake-up is seen once.
        let event = unsafe { CreateEventW(null(), 0, 0, EVENT) };
        if event.is_null() {
            return Err(io::Error::last_os_error());
        }
        let event = event as usize;
        std::thread::Builder::new()
            .name("single-instance".into())
            .spawn(move || {
                while unsafe { WaitForSingleObject(event as _, INFINITE) } == WAIT_OBJECT_0 {
                    on_wake();
                }
            })?;
        Ok(())
    }

    pub fn wake(_dir: &Path) -> io::Result<()> {
        unsafe {
            let event = OpenEventW(EVENT_MODIFY_STATE, 0, EVENT);
            if event.is_null() {
                return Err(io::Error::last_os_error());
            }
            // The user just started us, so we may bring a window to the front;
            // pass that right on to the running instance.
            AllowSetForegroundWindow(ASFW_ANY);
            let ok = SetEvent(event);
            CloseHandle(event);
            if ok == 0 {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn a_second_start_wakes_the_first() {
        let dir =
            std::env::temp_dir().join(format!("jabberwrite-instance-test-{}", std::process::id()));
        let (tx, rx) = mpsc::channel();
        assert!(acquire(&dir, move || tx.send(()).unwrap()));
        assert!(!acquire(&dir, || {}));
        rx.recv_timeout(Duration::from_secs(5)).unwrap();
        // Without this, an updated version could not start.
        release();
        assert!(acquire(&dir, || {}));
        release();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
