# Jabberwrite

**Talk to your coding agent instead of typing.** Press a shortcut, speak your prompt, press it again: the text is pasted into whatever window has focus.

![Jabberwrite dictating into a coding agent; the small badge at the bottom shows that it is recording](assets/screenshot.png)

- **Built for agentic workflows.** Long, detailed prompts are faster to say than to type. Works with any terminal, editor or chat box.
- **Dead simple.** One shortcut, a tray icon, a tiny badge while recording. No accounts, no cloud, no bells and whistles.
- **Multilingual.** 25 languages, no language setting needed. Switch languages from one prompt to the next.
- **Fast and private.** Runs fully offline on your machine after a one-time model download (~670 MB).
- **Windows and Linux.** The code should also work on macOS, but there are currently no builds for it.

## Usage

1. Install the build for your platform from [Releases](https://github.com/marklechtermann/jabberwrite/releases).
2. Start Jabberwrite. It lives in the system tray. On first launch it downloads the speech model; the tray menu shows progress.
3. Press **Ctrl+Super** (Windows/Linux) or **Ctrl+Cmd** (macOS) and release it to start recording. Press and release again to stop. The transcript is pasted into the focused window.

While you speak, Jabberwrite already recognizes every part that ended with a pause and shows the text above the microphone badge. So there is little left to do when you stop, even after a long dictation. The preview starts after about eight seconds of speech. It can be turned off in Settings, e.g. because it is visible when you share your screen.

Change the shortcut via tray → **Settings…**. There you can also enable **Start Jabberwrite when I log in** (off by default; on Windows this adds a `Run` entry in your user profile).

If the text landed in the wrong window, tray → **Copy Last Text** puts the most recent recognized text back in the clipboard.

Words that come out wrong can be fixed in Settings → **Dictionary**. Usually the correct spelling is enough: with **Tauri** in the dictionary, "Taury" and "Tori" are corrected, because they sound the same. Very short words are not matched by sound.

If a word is recognized as something that sounds different, enter that too, several forms separated by commas, e.g. **nginx** ← `engine x, engine ex`. Every form is replaced by the correct spelling, in any case and with or without spaces or hyphens ("Engine X", "engine-x", "EngineX"). Leave out ordinary words, since every form is replaced wherever it appears.

The quickest way is the **History**: select the wrong words in a text, click **Fix a word…** and enter the correct spelling. Or click **Learn a word…** in the dictionary: type the correct spelling, then just say the word five times, pausing after each one. Afterwards you see what was heard, can edit the list, try it out and save.

If words are still missed, **Listen for these words during recognition** makes the recognizer itself prefer them. That is more accurate, but takes about three times as long.

### Updating

Updates are checked only when you ask: tray → **Check for Updates…**, or **Settings… → Updates**. If a newer release exists, Jabberwrite offers to install it and restarts itself. Updates are signed; the app rejects anything not signed with the project key. Builds from before this feature (and the old `.msi`) must be updated by hand once, using the NSIS installer.

### Platform notes

- **macOS:** there are currently no builds or tests for it. It should still work when built from source (see [Development](#development)). Grant Microphone, Input Monitoring and Accessibility permissions, then restart the app.
- **Windows:** builds are unsigned; SmartScreen may warn on first launch.
- **Linux, X11:** works out of the box.
- **Linux, company machines:** prefer the `.deb`. An AppImage runs from a temporary mount under `/tmp`, and endpoint security tools (EDR) may flag it there as "process memory injection from a writable directory". The trigger is normal desktop work (overlay drawing, the paste keystroke), not injected code. The `.deb` installs to `/usr/bin` and gets the same updates.
- **Arch Linux:** install the `.pkg.tar.zst` from the release with `sudo pacman -U Jabberwrite_<version>_x86_64.pkg.tar.zst`. In-app updates install the new package through pacman and ask for your password via polkit (ADR 0010).
- **Linux, Wayland (GNOME, KDE):** pasting goes through the desktop's Remote Desktop portal: on the first dictation the desktop asks once whether Jabberwrite may control the keyboard, and it may show a remote-control indicator while Jabberwrite runs. The global hotkey works out of the box through the desktop's Global Shortcuts portal: on first start the desktop asks once to confirm the shortcut. That shortcut needs a regular key, so the default Ctrl+Super is offered as **Ctrl+Super+Space**; change it in the dialog or later in the desktop's settings (not in Jabberwrite's). For this, Jabberwrite writes a hidden `~/.local/share/applications/io.github.marklechtermann.jabberwrite.desktop`. To keep modifier-only shortcuts like Ctrl+Super, add your user to the group `input` (`sudo usermod -aG input $USER`), log out and back in (or reboot), and restart Jabberwrite; it then reads keyboard devices in `/dev/input` instead. The group only applies to new sessions: check that `id` lists `input`. Until then the log in `~/.local/share/jabberwrite/logs/` contains a line `no keyboard access …`. Any member of `input` can read all keyboards; the app reads keystrokes only to match the shortcut and does not store or send them. With `/dev/input`, shortcut letters match the US key positions, so on other layouts they follow the physical key. Compositors without the portal (sway and other wlroots) need the group `input`. The recording badge needs `zwlr_layer_shell_v1` (KDE, sway and other wlroots compositors); GNOME shows no badge.

## Configuration

Settings are stored as JSON and can be edited by hand (restart to apply):

| OS      | Path                                                 |
| ------- | ---------------------------------------------------- |
| Linux   | `~/.config/jabberwrite/config.json`                  |
| Windows | `%APPDATA%\jabberwrite\config.json`                  |
| macOS   | `~/Library/Application Support/jabberwrite/config.json` |

```json
{
  "shortcut": "Ctrl+Super",
  "paste_shortcut": "Ctrl+V",
  "model_path": null,
  "clear_history_on_exit": false,
  "copy_to_clipboard": false,
  "sound_cues": false,
  "show_preview": true,
  "dictionary": [],
  "dictionary_hotwords": false,
  "dictionary_boost": 3.0
}
```

- `shortcut`: modifiers (`Ctrl`, `Shift`, `Alt`, `Super`/`Cmd`) plus at most one key, e.g. `Ctrl+Alt+Space`. Modifier-only shortcuts fire on release.
- `paste_shortcut`: keystroke used to paste, e.g. `Ctrl+Shift+V` for Linux terminals.
- `clear_history_on_exit`: delete the recognition history when Jabberwrite quits (also in Settings).
- `copy_to_clipboard`: keep the recognized text in the clipboard after pasting (also in Settings). When `false`, the previous clipboard text is restored; non-text clipboard content (e.g. images) cannot be restored.
- `sound_cues`: play a short rising chime when recording starts and a falling one when it stops (also in Settings).
- `show_preview`: show the recognized text above the badge while you speak (also in Settings).
- `dictionary`: terms written as they should appear (also in Settings). Words that sound like a term are replaced by it. An entry can also be `{ "term": "nginx", "sounds_like": ["engine x"] }`: every spoken form is replaced as well. A spoken form may belong to only one term.
- `dictionary_hotwords`: also prefer the terms without `sounds_like` during recognition (also in Settings). Terms with `/`, `:`, `#` or `@` are left out.
- `dictionary_boost`: how strongly these hotwords are preferred. Higher values catch more terms but start to replace similar-sounding words.

Every recognized text is also appended to `history.jsonl` in the data directory (`~/.local/share/jabberwrite/` on Linux, `%LOCALAPPDATA%\jabberwrite\` on Windows, `~/Library/Application Support/jabberwrite/` on macOS), one JSON object per line. Settings lists the entries with a Copy button.
- `model_path`: directory with `encoder.int8.onnx`, `decoder.int8.onnx`, `joiner.int8.onnx` and `tokens.txt`, to use your own copy of the model. `dictionary_hotwords` also needs `bpe.vocab`.

## Development

Requirements: Rust (stable), and on Linux:

```sh
sudo apt-get install libasound2-dev libfontconfig-dev
```

```sh
cargo run
cargo test
```

The user interface is written in [Slint](https://slint.dev) (`ui/`); there are [extensions for editors](https://docs.slint.dev/latest/docs/slint/guide/tooling/manual-setup/) with a live preview.

To build the installers into `dist/` (Linux and Windows):

```sh
cargo install cargo-packager --version 0.11.8 --locked
scripts/package.sh
```

After every change to `Cargo.lock`, run `node scripts/generate-licenses.mjs`, the only thing that needs Node.js.

To compare speech models on your own voice, record a few dictations as `.wav`, put the correct text next to each as `.txt` with the same name, and run (separate the model directories with `;` on Windows):

```sh
JABBERWRITE_TEST_MODELS=~/.local/share/jabberwrite/models/parakeet-tdt-0.6b-ultra-int8:~/.local/share/jabberwrite/models/orukeet-v0.1.0-int8 \
JABBERWRITE_TEST_WAVS=~/dictations \
  cargo test --release compare_models -- --ignored --nocapture
```

### Releasing

Release builds sign their updates (ADR 0005). One-time setup:

```sh
npx @tauri-apps/cli@2.12.4 signer generate -w ~/.config/jabberwrite-release.key
gh secret set TAURI_SIGNING_PRIVATE_KEY < ~/.config/jabberwrite-release.key
gh secret set TAURI_SIGNING_PRIVATE_KEY_PASSWORD   # only if you set a password
```

Paste the content of the `.pub` file into `PUBLIC_KEY` in `src/update/release.rs`. Keep a backup of the private key: without it, installed apps can never update again.

Planning lives in [`docs/`](docs/) ([ideas](docs/ideas.md), specs, ADRs); see [AGENTS.md](AGENTS.md).

## Credits

- Speech recognition: [Parakeet Ultra](https://huggingface.co/moondream/parakeet-ultra) by Moondream, a fine-tune of [NVIDIA Parakeet TDT 0.6B v3](https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3), in the [INT8 export](https://huggingface.co/csukuangfj/sherpa-onnx-nemo-parakeet-tdt-0.6b-ultra-int8) of the sherpa-onnx project. The model weights are licensed under [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) and downloaded at runtime; they are not part of this repository.
- Runtime: [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx) (Apache-2.0).
- User interface: [Slint](https://slint.dev), used under its royalty-free license.
- All other open source components and their license texts are listed in [ACKNOWLEDGEMENTS.md](ACKNOWLEDGEMENTS.md) and in the app under Settings > Licenses. The file is generated with `node scripts/generate-licenses.mjs`.

## License

Copyright 2026 Mark Lechtermann. Licensed under [Apache-2.0](LICENSE).

The binaries contain Slint, whose [royalty-free license](https://github.com/slint-ui/slint/blob/master/LICENSES/LicenseRef-Slint-Royalty-free-2.0.md) has its own terms: if you redistribute Jabberwrite, keep the "Made with Slint" badge in Settings → About, and do not put it on embedded devices. Alternatively, Slint can be used under GPLv3 (ADR 0019).
