---
status: accepted
date: 2026-12-28
---

# 0016: Dictionary terms are found by their sound

## Context

A term without spoken forms was a hotword (ADR 0011), which makes recognition about three times slower. That is too slow to recognize while the user speaks (ADR 0017). Spoken forms (ADR 0012) are fast but only catch the exact spellings that were entered, and the model writes "Taury", "Tori" or "Tauri" for the same word.

## Decision

- After spoken forms, words that sound like a term are replaced by it (`sound.rs`). Every word gets a key in which spellings that sound alike in German or English are equal. This applies to all terms, with or without spoken forms.
- Keys of 4 to 6 sounds must be equal. Longer ones may differ by 15 %. Terms with a shorter key are not matched by sound; Settings asks for a spoken form.
- Restrictions, each against wrong replacements seen in tests:
  - More words than the term has ("Super Base" for "Supabase") need an equal key of at least 6 sounds. Otherwise "with the" becomes "Vite".
  - Up to 4 letters, a difference in case alone is ignored: "rest" is not "REST".
  - A term with an ending ("Repositorys") stays, digits must be equal, and words are not joined across a comma or sentence end.
- Hotwords become an option, `dictionary_hotwords`, off by default. It applies to terms without spoken forms, in addition to matching by sound.

No word list decides what an ordinary word is: it would be needed for 25 languages.

## Consequences

- Entering the correct spelling is enough for most terms, at almost no cost in time.
- Users with hotwords lose the beam search until they enable the option.
- Ordinary words that sound like a term are still replaced. With 88 technical terms, about 10 of 160,000 words of ordinary German and English text were changed wrongly, e.g. "stating" to "Staging".
- Terms that sound nothing like they are written (nginx, kubectl) still need spoken forms.
