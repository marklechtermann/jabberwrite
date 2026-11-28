---
status: accepted
date: 2026-11-28
---

# 0012: Dictionary entries with spoken forms, replaced after recognition

## Context

Hotwords (ADR 0011) only bias the decoder towards the tokens of a term as written. Terms that are spoken very differently from how they are written never match: "nginx" is spoken "engine x", the model emits the tokens for "engine x", and the tokens of "nginx" do not fit that audio. In a real dictation of such a term, the model wrote the same spoken form every time; only the case varied.

## Decision

- A dictionary entry can carry one or more spoken forms (`sounds_like`): what the recognizer writes for the term. After recognition, every spoken form is replaced by the term.
- Matching ignores case, requires whole words at both ends and treats spaces, hyphens or nothing between the words of a spoken form as equal: "engine x" also matches "Engine X", "engine-x" and "EngineX". Longer spoken forms are replaced first. The term is inserted literally.
- Entries with spoken forms are not passed as hotwords and do not switch to beam search. A dictionary with only such entries keeps greedy speed.
- Only hotwords are limited to sherpa-onnx's characters (no `/ : # @`); a term with a spoken form may contain any character, e.g. "C#".
- In `config.json` a plain entry stays a string; an entry with spoken forms is `{ "term": ..., "sounds_like": [...] }`. Older config files stay valid.
- The replacement happens in `Engine::transcribe`, so history, clipboard and paste all get the replaced text.

## Consequences

- Users have to find out once what the recognizer writes for a term (e.g. from the history) and enter it.
- A spoken form that is also an ordinary phrase is replaced everywhere it appears. Settings and README say what is matched.
- Beam search for an entry with spoken forms (hotword on the spoken form) was not added: the recognizer already produced the spoken form consistently, and it would cost three times the decoding time.
