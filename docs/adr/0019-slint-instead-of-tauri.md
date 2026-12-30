---
status: accepted
date: 2026-12-29
---

# 0019: Slint instead of Tauri

## Context

Jabberwrite spends its life in the tray. Tauri (ADR 0001) drew its settings window and the recording badge with the system's web engine, which also ran while no window was open: about 370 MB on Linux, without the speech model. The project needed Node.js, npm and TypeScript next to Rust, and the Linux packages depended on WebKitGTK.

What Tauri did for us was small: a tray menu, one settings window, a badge, the updater, a few plugins and the installers. The badge on Wayland, the hotkeys, pasting and the Arch update were native already.

Alternatives considered:

- **egui or iced**: similar in size, but without a tray icon of their own, and the look would be ours to build.
- **GTK or native widgets for each platform**: one more toolkit to ship on Windows and macOS, or three user interfaces.
- **Slint**: its own small renderer, a declarative language close to what the React components were, widgets with light and dark mode, accessibility and a tray icon.

## Decision

- **Slint 1.19** for the settings window, the messages and the tray menu, with the winit backend and the software renderer. No GPU driver is loaded for a window that is rarely open. The user interface is in `ui/*.slint`, its logic in `src/ui.rs` and `src/ui/`.
- **The badge and the text preview** are drawn by our own small rasterizer (`src/overlay/draw.rs`: shapes, and text with parley and swash) and shown by one file for each system: a layered window on Windows, a panel on macOS, an override-redirect window on X11, layer-shell on Wayland. Such a window must never take the focus and must let clicks through, which no toolkit guarantees everywhere. All four show the same pictures.
- **One crate** at the root of the repository, without npm. Tray-only as before: no Dock icon and no taskbar entry, closing the settings hides them.
- **Updates**: our own updater (`src/update/`) replaces `tauri-plugin-updater`. It reads the same `latest.json`, checks the same minisign signatures with the same key and installs as before: NSIS installer, `.app` bundle, AppImage, `dpkg` and `pacman` (ADR 0005, 0010). The `.deb` now carries the package-format marker too.
- **Installers** come from `cargo-packager`, which began as a copy of Tauri's bundler. The NSIS script is ours (`packaging/windows/installer.nsi`) and keeps the folders and registry keys, so old installations are updated in place.
- **Releases** (`release.yml`): all packages are built first, then signed in one job, which alone sees the key (with the signer of the Tauri CLI, because the one of cargo-packager rejects our key without a password), writes `latest.json` and publishes. A release can no longer be incomplete.
- **No macOS packages for now**: CI and releases cover Linux and Windows. The code for macOS stays and should work, but is not built or tested. Installed macOS copies get no further updates.
- **License**: Slint is used under its royalty-free license 2.0. It allows desktop applications of any license, so Jabberwrite stays under Apache-2.0 (ADR 0006). In return we show the "Made with Slint" badge in Settings → About.

This supersedes ADR 0001. It amends 0004 (no macOS builds, version in `Cargo.toml`, no frontend build), 0005 and 0010 (updater and release workflow), 0006 (allowed licenses), 0008 and 0018 (who draws the badge; no pango and cairo).

## Consequences

- Much less memory while idle: see the numbers in spec 0020.
- Building needs only Rust. On Linux, WebKitGTK, GTK and the appindicator library are gone; the tray icon speaks D-Bus directly.
- **The royalty-free license is not an open source license.** It excludes embedded devices and distributing Slint on its own. Who redistributes Jabberwrite must follow it as well, or use Slint under GPLv3, which then applies to the whole binary. A distribution that accepts only free software would choose the latter.
- Slint's `unstable-winit-030` feature and two properties of `TextInput` may change in any minor version, so it is pinned to 1.19. Upgrades are deliberate.
- We maintain more ourselves: the updater, the single-instance lock and four overlay windows.
- The tray icon needs a StatusNotifierItem host on Linux, as before with appindicator. Without one, starting Jabberwrite again opens the settings.
