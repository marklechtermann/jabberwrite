---
status: accepted, optional since 0016
date: 2026-11-28
---

# 0011: Dictionary via beam search with hotwords, only while it has terms

## Context

Users want a word list (names, product terms, jargon) that the recognizer prefers (issue #7). Replacing text after recognition only fixes misspellings we already know. The bias has to happen in the decoder.

sherpa-onnx supports hotwords (contextual biasing) for NeMo TDT transducers, but only with `modified_beam_search`. Beam search on TDT was broken up to 2.0.1 and fixed in k2-fsa/sherpa-onnx#4084, released in 2.0.2. 2.0.2 also has #4224 (no crash on a misconfigured hotword setup) and #4088 (hotwords given as tokens). The Orukeet archive ships a real SentencePiece `bpe.vocab` (merge ranks matching `tokenizer.json`), so sherpa-onnx tokenizes hotwords the way the model emits them.

A spike with sherpa-onnx 2.0.3 on synthetic German and English clips (Piper TTS, 8-core VM, CPU) showed:

| Decoding | Time for 12 clips (53 s audio) | Terms recognized |
|---|---|---|
| greedy (before) | 12.9 s | none of the test terms |
| beam search, 4 paths, no hotwords | 42.3 s | same text as greedy |
| beam search, 4 paths, hotwords, boost 3.0 | 43.3 s | Orukeet, Supabase, Vite, Tauri, kubectl |
| beam search, 4 paths, hotwords, boost 5.0 | similar | more terms, but damages nearby words ("for auth" → "F") |
| beam search, 2 paths, hotwords, boost 3.0 | 24.5 s | misses Tauri; other words get worse |

Control sentences with similar-sounding words ("Tauben", "Hetzer", "hetzen") stayed unchanged at boost 3.0. Beam search costs about three times the decoding time of greedy search, much more than expected; the hotwords themselves add almost nothing.

## Decision

- Update sherpa-onnx to 2.0.3.
- Decode with greedy search while the dictionary is empty and with `modified_beam_search` (4 active paths, `length_reward = 0.5`) while it has terms. Users without a dictionary keep today's speed.
- The decoding method is fixed per recognizer, so adding the first term or removing the last one reloads the model in the background. Dictation keeps using the old engine until the new one is ready.
- Pass the terms per recording through `create_stream_with_hotwords`, so other edits need no reload.
- Default hotword boost (`hotwords_score`) 3.0, adjustable as `dictionary_boost` in `config.json`.
- Reject terms containing `/`, `:`, `#` or `@`. sherpa-onnx uses them as separators and options, and `#`/`@` are not in the model's vocabulary (an unparsable option aborts the process).

## Consequences

- With a dictionary, recognition takes about three times as long. Settings says so.
- During a reload, two engines are briefly in memory (about 1 GB each).
- The numbers come from synthetic speech. Real dictations may need a different boost; `dictionary_boost` allows tuning without a release.
- Tokens are case-sensitive: a term is matched as written. A lowercase term at the start of a sentence may not match.
- Terms spoken very differently from how they are written need a text replacement instead: dictionary entries with spoken forms (ADR 0012).
