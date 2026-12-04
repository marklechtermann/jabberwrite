---
status: accepted
date: 2026-12-04
---

# 0013: Dictionary wizard records raw takes and suggests spoken forms

## Context

Spoken forms (ADR 0012) need the user to know what the recognizer writes for a term. Until now they had to dictate the term and copy the result from the history. The history text has the dictionary applied, so existing entries hide what the model really writes, and a single dictation shows only one of the forms the model produces.

## Decision

- A wizard in Settings → Dictionary asks for the term, records it several times (default 5, at least 3), groups the results and offers them as spoken forms. A test step tries the draft before anything is saved.
- Wizard recordings are recognized **raw**: no hotwords, no spoken-form replacement, not written to the history (`record_start` with `raw: true`). With a beam-search engine and no hotwords the text equals greedy search (ADR 0011).
- Results are grouped with the matching rules of spoken forms: any case, and spaces, hyphens or nothing between words count as equal. Punctuation at both ends is removed.
- Results equal to the term are "already correct". Results that are another entry's term or spoken form are locked, so one spoken form never maps to two terms. Single words of at most 2 characters start unchecked, since they are nearly always ordinary words.
- The result is always a spoken-form entry. Only when every take was already correct can the user add the term as a hotword instead; this is opt-in because it costs about three times the decoding time.
- The test step applies the draft dictionary with `apply_dictionary` to a raw recording, so it shows the effect without saving or reloading the engine. Hotwords cannot be tested this way and skip the step.

## Consequences

- The term is spoken alone; inside a sentence the model may write it differently. The test step allows sentences, and a missed test result can be added as a further spoken form.
- Spoken forms the user leaves checked are replaced everywhere, including ordinary words. The wizard says so; it has no word list to detect them.
- Takes, the review and the "correct" rule were changed by ADR 0014 (hands-free takes, comma-separated review).
