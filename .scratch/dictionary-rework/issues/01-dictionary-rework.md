# 01: Rework dictionary page and wizard

Status: done

Implement `.scratch/dictionary-rework/spec.md`.

- [x] Wizard: only exact takes count as correct ("D Space" for "dSPACE" becomes a spoken form)
- [x] Backend: `record_take` with end-of-speech detection, cancel, progress events; no overlay/cues for takes
- [x] Validation: one spoken form per term, dedupe by matching key, 30 forms per term
- [x] Dictionary page: add with comma-separated forms, inline edit, remove, learn
- [x] Wizard: word → hands-free speaking (5 takes) → review with editable comma list, chips, try it
- [x] ADR 0014, README
- [ ] Try with real dictations (dSPACE ← D space, p space, die space) on Linux, Windows, macOS
