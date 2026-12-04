---
status: accepted
date: 2026-12-04
---

# 0014: Hands-free wizard takes with end-of-speech detection

## Context

The dictionary wizard (ADR 0013) needed a click or Space press to start and stop every take, and a checkbox list per variant. Users want to click once, say the word five times with a pause in between, and edit the result as one comma-separated list. Also, the wizard treated "D Space" as "already correct" for the term "dSPACE", because it compared takes with the matching key (any case, no spaces or hyphens). Such variants were never added, although the text was wrong.

## Decision

- A wizard take is one backend call (`record_take`): it records raw (ADR 0013), waits for speech, ends by itself after 0.7 s of silence and returns the raw text. It gives up after 10 s without speech (`no_speech`) and cuts speech after 6 s. `record_take_cancel` ends it without recognizing.
- End of speech is detected by frame energy (30 ms frames): the first 200 ms estimate the noise floor, speech is 3× above it (at least 0.008 RMS) for 90 ms. No VAD model: one spoken word close to the microphone does not need one, and it would be another download.
- Wizard takes show no overlay and play no sound cues: the start cue would be heard as speech, and the wizard shows the listening state and a level meter itself (`take` events).
- The wizard starts the next take 0.7 s after the previous one until five takes are recognized, then opens the review. Takes can be deleted while speaking; they are recorded again.
- Only a take written exactly like the term counts as correct. Case and spacing variants ("D Space", "dspace") become spoken forms.
- The review shows the term and all spoken forms as one comma-separated field (existing forms plus new ones), with chips to add or remove what was heard. The "Try it" test uses a take as well.
- A spoken form may belong to only one term; `save_dictionary` rejects a second one. Spoken forms are deduplicated with the matching key, at most 30 per term.

## Consequences

- In a noisy room a take may start on noise or end late; the level meter shows it, and Pause / deleting a take recover.
- A take started while the settings window closes keeps the microphone open until it times out (at most 10 s, or 6 s after speech starts).
- ADR 0013's per-variant checkbox list and the manual record button are replaced; its raw recognition and conflict rules stay.
