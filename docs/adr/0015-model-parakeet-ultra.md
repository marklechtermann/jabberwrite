---
status: accepted
date: 2026-12-28
---

# 0015: Speech model: Parakeet Ultra instead of Orukeet

## Context

ADR 0002 chose Orukeet. Since then Moondream released Parakeet Ultra, another fine-tune of NVIDIA Parakeet TDT 0.6B v3 with the same architecture, size, tokenizer and 25 languages. Measured with sherpa-onnx on an 8-thread VM, CPU only:

| | Orukeet | Parakeet Ultra |
|---|---|---|
| Word errors, 22 real German recordings (462 words) | 10.8 % | 6.5 % |
| Technical terms, 24 synthetic German prompts | 32 of 58 | 37 of 58 |
| Word errors, one 113 s recording | 19.4 % | 5.8 % |
| Decoding time per second of audio, 8 threads | 0.29 s | 0.26 s |

The samples are small, but published results on larger sets point the same way. Cohere Transcribe 2 Nano found more technical terms (42 of 58), but no sherpa-onnx release supports it yet, and it cannot use hotwords.

8 threads were slower than 4 (0.29 s against 0.19 s per second of audio).

## Decision

- Use the INT8 export of Parakeet Ultra by the sherpa-onnx project, still CPU only through sherpa-onnx.
- Download the single files from Hugging Face at a pinned commit and check size and SHA-256 of each. The archive on the sherpa-onnx release page is replaced from time to time, which would break the checksum of released versions.
- Use at most 4 threads and leave one CPU free, because recognition now also runs while recording (ADR 0017).
- Amplify very quiet recordings before recognition, as the model's documentation recommends.
- The weights are CC BY 4.0 (Moondream, based on NVIDIA Parakeet).

## Consequences

- Existing users download the new model once. The download is about 670 MB instead of 490 MB, because the files are not compressed; unpacking is gone.
- The old model stays in the data directory (`models/orukeet-v0.1.0-int8`, about 650 MB) until it is deleted by hand.
- `model_path` still accepts any model with the same file layout, including Orukeet.
- `live::tests::compare_models` compares models on your own recordings (see README).
