---
status: in-progress
adrs: [0019]
---

# 0020: Native user interface with Slint

## Goal

Replace Tauri, WebKit and React by a native user interface (ADR 0019), so that Jabberwrite needs little memory while it waits in the tray and builds without Node.js. Nothing changes for users: same settings, same badge, same updates.

## Scope

- Settings window with all topics, the wizard "Learn a word", tray menu, update messages.
- Badge and text preview on Windows, macOS, X11 and Wayland.
- Start at login, single instance, in-app updates, also from installed Tauri versions.
- Installers, Arch package, CI and release workflow.

## Out of scope

- New features and a new look.
- Code signing.

## Tasks

- [x] Slint user interface, tray and messages
- [x] Overlay for the four window systems
- [x] Updater, single instance, start at login
- [x] Packaging, CI, documentation
- [x] Type check and lints for Windows and macOS (from Linux)
- [x] Run on Windows (tried by the maintainer)
- [ ] Windows: installer and update from a Tauri version
- [ ] Run on macOS: the same, plus permissions
- [x] X11: settings, wizard, start at login, tray menu, hotkey, badge, preview and paste, with a real model and a simulated microphone (Xvfb)
- [x] Wayland: window and badge, also with fractional scaling (sway without a screen)
- [x] In-app update of the AppImage from the published release 0.1.41 (download, signature, replace, restart)
- [ ] Run on KDE and GNOME with Wayland: portal hotkey, paste, tray
- [ ] CI and one release

## Done when

- The open tasks above are checked on real machines.
- An installed 0.1.x version updates itself to a Slint version on every platform.
- Idle memory is a fraction of before.

## Measurements

Linux x86_64, X11 (Xvfb), release build without a speech model, so only the application itself. Memory is PSS over all processes.

| | Tauri (0.1.41) | Slint |
| --- | --- | --- |
| Memory in the tray | 363–377 MB | 37 MB |
| Memory with the settings open | not measured | 48 MB |
| `.AppImage` | 99 MB | 26 MB |

With the speech model loaded, the whole application needs about 840 MB; the model dominates.
