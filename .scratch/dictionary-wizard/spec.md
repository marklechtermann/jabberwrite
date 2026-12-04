# Dictionary wizard: learn spoken forms by recording a term

Status: done (UI replaced by .scratch/dictionary-rework/spec.md)

A guided dialog in Settings → Dictionary. The user types a term, speaks it several times, picks which of the recognized variants become spoken forms (`sounds_like`, ADR 0012), tries the result in a test area and saves.

## Entry points

- Button **Wizard…** next to the add row of the Dictionary section.
- Button **Train** on every existing dictionary row; opens the wizard with the term filled in.
- Modal dialog inside the settings window, steps 1–4 shown at the top. The global hotkey is paused while it is open. Escape or **Cancel** discards everything. UI text is English.

## Step 1: Term

The user types the correct term, e.g. "nginx".

## Step 2: Record

- One recording per take, started and stopped with a button or the Space key. Progress "3 / 5".
- Default 5 takes; **Next** is enabled from 3 takes; more takes are always possible.
- Takes are recognized **raw**: no hotwords, no spoken-form replacement, not written to the history. Otherwise existing entries would hide what the model really writes.
- The text of each take appears at once in a list; each take can be deleted (cough, slip). No audio playback.
- A take without text does not count: "Nothing recognized, please try again".

## Step 3: Variants

- Punctuation at both ends of a take is removed ("engine x." → "engine x").
- Takes are grouped with the matching rules of spoken forms: case-insensitive; spaces, hyphens or nothing between words count as equal.
- One row per variant: count, checkbox, editable text. All variants map to the term from step 1.
- A variant equal to the term is shown as "already correct" and is not added.
- A variant already among the term's spoken forms is shown as "already saved".
- Single-word variants of at most 2 characters start unchecked.
- A variant equal to another entry's term or spoken form is locked: "belongs to *X*".
- Fixed hint: every variant is replaced wherever it appears; uncheck ordinary words.
- If every take was already correct: "Already recognized correctly, no entry needed" and an unchecked option **Add as hotword anyway** (beam search, about 3× slower).

## Step 4: Test

- Tests the draft: raw recognition, then the dictionary including the draft entry is applied. Nothing is saved yet. Whole sentences are allowed.
- Hit: ✓ and the term highlighted. Miss: ✗, the raw text and an editable field with **Add as spoken form**. Counter "x / n correct".
- In the hotword case this step is skipped with the hint that hotwords work after saving.

## Saving

- Only **Save** writes `config.json` (via `save_dictionary`). An existing entry with the same term gets the new spoken forms merged without duplicates.

## Backend

- `record_start` takes an optional `raw` flag; a raw recording skips dictionary and history.
- New command `apply_dictionary(text, terms)` applies spoken-form replacement for the test area.

## Docs

README section, ADR 0013.
