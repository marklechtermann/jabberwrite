# Dictionary rework: comma-separated wrong forms, editable entries, hands-free wizard

Status: done

Replaces the UI of `.scratch/dictionary-wizard/spec.md`. Decisions: ADR 0014 (builds on 0011–0013).

## Goal

One word, several ways Jabberwrite gets it wrong, all fixed to the correct spelling:

    "D space", "p Space", "die space"  →  dSPACE

Entries are added by hand or learned by speaking, and can be edited and removed. UI text is English.

## Dictionary page (Settings → Dictionary)

- Short explanation with the dSPACE example.
- **Learn a word…** (primary) opens the wizard.
- Add row: *Correct spelling* + *Recognized as* (comma-separated; `;` and line breaks also split) + **Add**. Enter adds.
- List: one row per entry: term, `← form, form, …` (or "hotword"), **Edit**, **Learn**, **Remove**.
- **Edit** turns the row into the same two fields with **Save** / **Cancel** (Enter / Escape). Renaming is allowed.
- Errors shown at the field: empty spelling, spelling already in the dictionary, a form already listed for another term.
- An entry without forms stays a hotword (ADR 0011); a note explains it is slower.

## Wizard ("Learn a word")

1. **Word**: "How should it be written?" → Start (Enter). Skipped when opened with **Learn** on a row.
2. **Speak**, hands-free: "Say *dSPACE* — just the word, then pause." Counter `n / 5`, dots, listening indicator with level meter ("Speak now" / "Listening…" / "Recognizing…"). Each take ends by itself after a short pause; the next starts 0.7 s later. No clicks needed.
   - Takes list with ✕ to delete (it is recorded again).
   - Nothing recognized: "Nothing recognized. Say it again." and the take repeats.
   - 10 s silence: pauses with "Didn't hear anything", **Continue**.
   - **Pause** / **Continue**, **Review now** (from one take).
   - After 5 takes the review opens by itself.
3. **Review**: editable *Correct spelling*, editable *Recognized as* (comma-separated, prefilled with the existing forms plus everything new that was heard). Chips "what Jabberwrite heard" with count; click adds or removes. Exactly-correct takes, very short single words (≤ 2 characters, left out by default) and forms of other entries (locked: "belongs to X") are marked.
   - **Try it**: one hands-free take, the draft is applied, ✓/✗ with the term highlighted; a miss offers *Add "…"*.
   - **Record again**: five more takes, merged into the field.
   - **Save** writes the entry (replacing the trained one). Escape / **Cancel** discards.

## Backend

- `record_take` → `{ kind: "text", text } | { kind: "empty" } | { kind: "no_speech" } | { kind: "cancelled" }`, emits `take` `{ state, level }`. `record_take_cancel`.
- Energy-based end-of-speech detection (`endpoint.rs`).
- `record_start` loses the `raw` flag (only takes are raw now).
- `save_dictionary`: a spoken form may belong to only one term; forms deduplicated by matching key; up to 30 per term.

## Out of scope

VAD model, per-form statistics, import/export, regular expressions.
