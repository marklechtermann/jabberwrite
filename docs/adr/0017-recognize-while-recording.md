---
status: accepted
date: 2026-12-28
---

# 0017: Recognize finished parts while recording

## Context

Recognition started when the recording stopped, so the wait grew with its length. The model is not a streaming model, but it can recognize parts. It also gets worse on long recordings; its documentation recommends parts of 15 to 20 s, cut at silence.

## Decision

- While recording, a thread cuts the audio at pauses (`segment.rs`) and recognizes every finished part (`live.rs`). After the stop only the last part is left.
- A part is at least 8 s long and ends at a pause of 0.7 s. From 15 s on a pause of 0.35 s is enough, from 20 s on 0.2 s. Without any pause it is cut at the quietest moment after 28 s.
- A pause is measured relative to the speaker's own level and the background noise, so there is no fixed threshold. No voice activity model: it would be another download.
- Silent parts are not recognized, since the model may invent words for them.
- The parts are joined with a space. If a part ends with a period and the next one goes on in lowercase, the period is dropped. Then the dictionary is applied to the whole text.
- The text is still pasted once, at the end. Pasting parts would put them into another window when the focus changes.
- The dictionary wizard still recognizes its single words as a whole.

## Consequences

- The wait after the stop depends on the last part, not on the whole recording. On an 8-thread VM without a GPU, a 57 s recording took up to 39 s as a whole; in the app, the wait after a 30 s dictation was 1 s.
- Accuracy stays about the same: 29 word errors as a whole and 31 in parts on 302 words. Minimum lengths of 5, 8 and 12 s made no clear difference (93, 94 and 86 errors on 795 words).
- A pause for thought in the middle of a sentence can leave a wrong period or capital letter there.
- The CPU is busy while the user speaks. On a CPU slower than real time the parts queue up, and nothing is lost.
