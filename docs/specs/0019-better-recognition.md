---
status: in-progress
adrs: [0015, 0016, 0017, 0018]
---

# 0019: Better and faster recognition

## Goal

Fewer wrong words, especially technical terms, and less waiting after a long dictation, on machines without a GPU.

## Scope

- Parakeet Ultra as speech model, 4 threads, quiet recordings amplified (ADR 0015).
- Dictionary terms are found by their sound; hotwords are optional (ADR 0016).
- History → **Fix a word…**: select wrong words, enter the correct spelling, and both go into the dictionary.
- Parts of a dictation are recognized while it is still spoken (ADR 0017).
- The recognized text is shown above the badge and can be turned off (ADR 0018).

## Out of scope

A dictionary shipped with common technical terms, terms from the current project, microphone picker, recording before the shortcut is pressed, GPU, pasting while speaking.

## Tasks

- [x] Model download and settings
- [x] Matching by sound, option for hotwords, correction from the history
- [x] Segmenter and recognition while recording
- [x] Preview on Windows, macOS, X11 and layer-shell compositors
- [x] README, ADRs, licenses
- [ ] Try with real dictations on Linux, Windows and macOS

## Done when

- A dictation of one minute is pasted a few seconds after the stop on a machine without a GPU.
- A dictionary term without further forms corrects a similar-sounding spelling.
- The text of finished parts appears above the badge while speaking.
