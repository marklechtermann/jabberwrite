---
status: in-progress  # draft | accepted | in-progress | done
adrs: [0011, 0012]
---

# 0018: Dictionary entries with spoken forms

## Goal

Some terms are spoken very differently from how they are written and are not fixed by hotwords: "nginx" always comes out as "engine x". Let users say what the recognizer writes for a term, and replace it with the term.

## Scope

- A `dictionary` entry is a string (hotword, as before) or `{ "term": "nginx", "sounds_like": ["engine x"] }`.
- After recognition every spoken form is replaced by its term: whole words, any case, spaces, hyphens or nothing between its words. Longer spoken forms first.
- Entries with spoken forms are no hotwords and do not need beam search (ADR 0012).
- Spoken forms are trimmed, inner whitespace collapsed, duplicates (ignoring case) dropped; at most 10 per entry and 60 characters each. `/ : # @` are allowed in terms with spoken forms.
- Settings → **Dictionary**: an optional "Sounds like" field next to the term (several forms separated by commas); the list shows "term ← spoken forms".
- Applies to the hotkey and to the test recording in Settings; history, clipboard and paste get the replaced text.

## Out of scope

Editing an entry in place (remove and add it again), regular expressions, replacements independent of the dictionary, LLM cleanup.

## Tasks

- [x] Entry type with backward-compatible config format
- [x] Replacement after recognition, greedy search for spoken-form entries
- [x] Settings field and list
- [x] README, ADR 0012
- [ ] Try with real dictations ("nginx" ← "engine x")

## Done when

- With "nginx" ← "engine x" in the dictionary, dictating "nginx" pastes "nginx".
- A dictionary with only spoken-form entries is as fast as an empty one.
- An existing `config.json` with a list of strings loads unchanged.
