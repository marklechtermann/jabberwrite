---
status: in-progress  # draft | accepted | in-progress | done
adrs: [0011]
---

# 0017: Dictionary

## Goal

Names, product terms and jargon often come out wrong ("Superbase" instead of "Supabase", "Hauri" instead of "Tauri"). Let users maintain a dictionary of such terms, built up over time, that the recognizer prefers (issue #7).

## Scope

- Config option `dictionary` (list of terms, default empty) and `dictionary_boost` (default 3.0, only in `config.json`).
- Settings → **Dictionary**: a field to add a term (Enter or "Add"), the list of terms with "Remove" per term. Every change is saved immediately.
- Terms are trimmed, inner whitespace is collapsed, duplicates are dropped. Terms with `/`, `:`, `#` or `@`, longer than 60 characters, or more than 500 terms are rejected with a message.
- While the dictionary has terms, recognition uses beam search with the terms as hotwords; otherwise greedy search as before (ADR 0011). Switching between the two reloads the model in the background.
- Applies to the hotkey and to the test recording in Settings.
- Settings explains that recognition takes about three times as long while the dictionary has terms.

## Out of scope

Text replacements after recognition (see spec 0018), per-term boost, adding terms from the history, import/export, automatic case variants.

## Tasks

- [x] sherpa-onnx 2.0.3
- [x] Config fields and validation
- [x] Greedy/beam search switch with background reload
- [x] Hotwords per recording
- [x] Settings topic and backend command
- [x] README, ADR 0011
- [ ] Try with real dictations on Linux, Windows and macOS

## Done when

- A term added in Settings is recognized in the next dictation where it was wrong before.
- With an empty dictionary, recognition is as fast as before.
- Adding the first term and removing the last one reload the model without blocking dictation.
