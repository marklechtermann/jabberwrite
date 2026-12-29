/** A plain term, found by its sound, or a term with the spoken forms it also replaces, as stored in config.json. */
export type DictionaryEntry = string | { term: string; sounds_like?: string[] };

export const entryTerm = (entry: DictionaryEntry) => (typeof entry === "string" ? entry : entry.term);
export const entrySoundsLike = (entry: DictionaryEntry) =>
  typeof entry === "string" ? [] : (entry.sounds_like ?? []);

/** Remove punctuation and whitespace at both ends; the model often ends a lone word with a period. */
export const cleanTake = (text: string) => text.replace(/^[\p{P}\s]+|[\p{P}\s]+$/gu, "");

const collapse = (text: string) => text.trim().replace(/\s+/g, " ");

/**
 * Comparison key with the matching rules of spoken forms (ADR 0012): any case, and spaces,
 * hyphens or nothing between words count as equal.
 */
export const variantKey = (text: string) => text.toLowerCase().replace(/[\s-]+/g, "");

/** Add `forms` to `list`, skipping empty ones and ones that match the same text as an earlier one. */
export function addForms(list: string[], forms: string[]): string[] {
  const out = [...list];
  for (const form of forms.map(collapse)) {
    if (form && !out.some((f) => variantKey(f) === variantKey(form))) out.push(form);
  }
  return out;
}

/** "D space, p space,  die space" → ["D space", "p space", "die space"]. */
export const parseForms = (text: string) => addForms([], text.split(/[,;\n]/));

export const formatForms = (forms: string[]) => forms.join(", ");

export const makeEntry = (term: string, forms: string[]): DictionaryEntry =>
  forms.length ? { term: collapse(term), sounds_like: forms } : collapse(term);

/**
 * The dictionary with the entry `original` (null: a new entry) replaced by `term` with exactly
 * `forms`. Returns an error message instead if the change would clash with another entry.
 */
export function upsertEntry(
  dictionary: DictionaryEntry[],
  original: string | null,
  term: string,
  forms: string[],
): DictionaryEntry[] | string {
  const name = collapse(term);
  if (!name) return "The correct spelling cannot be empty.";
  const others = dictionary.filter((e) => entryTerm(e) !== original);
  if (others.some((e) => entryTerm(e) === name)) return `"${name}" is already in the dictionary. Edit that entry instead.`;
  for (const form of forms) {
    const owner = others.find((e) => entrySoundsLike(e).some((f) => variantKey(f) === variantKey(form)));
    if (owner) return `"${form}" is already listed for "${entryTerm(owner)}".`;
  }
  const entry = makeEntry(name, forms);
  const index = original === null ? -1 : dictionary.findIndex((e) => entryTerm(e) === original);
  if (index < 0) return [...dictionary, entry];
  return dictionary.map((e, i) => (i === index ? entry : e));
}

/**
 * The dictionary with `form` added as something `term` is recognized as; creates the entry if needed.
 * Returns an error message instead if the change would clash with another entry.
 */
export function addCorrection(dictionary: DictionaryEntry[], form: string, term: string): DictionaryEntry[] | string {
  const entry = dictionary.find((e) => entryTerm(e) === collapse(term));
  return upsertEntry(
    dictionary,
    entry === undefined ? null : entryTerm(entry),
    term,
    addForms(entry === undefined ? [] : entrySoundsLike(entry), [cleanTake(form)]),
  );
}

export type VariantStatus =
  /** Will be added as a spoken form. */
  | { kind: "new" }
  /** Written exactly like the term: nothing to fix. */
  | { kind: "correct" }
  /** Single word of at most 2 characters: almost always an ordinary word, left out. */
  | { kind: "short" }
  /** Already a spoken form of another term. */
  | { kind: "conflict"; owner: string };

export type Variant = { text: string; count: number; status: VariantStatus };

/**
 * Group the takes of a term into variants and classify each against the rest of the dictionary
 * (`original` is the entry being trained, if any). Only a take written exactly like the term is
 * correct; "D Space" for "dSPACE" still needs a spoken form.
 */
export function groupTakes(
  takes: string[],
  term: string,
  dictionary: DictionaryEntry[],
  original: string | null,
): Variant[] {
  const name = collapse(term);
  const owners = new Map<string, string>();
  for (const entry of dictionary) {
    if (entryTerm(entry) === original) continue;
    // Another term itself: replacing it would break that term.
    for (const form of [entryTerm(entry), ...entrySoundsLike(entry)]) owners.set(variantKey(form), entryTerm(entry));
  }

  const groups = new Map<string, Variant>();
  for (const take of takes.map((t) => collapse(cleanTake(t))).filter(Boolean)) {
    const exact = take === name;
    const key = exact ? `=${take}` : variantKey(take);
    const group = groups.get(key);
    if (group) {
      group.count++;
      continue;
    }
    const owner = owners.get(variantKey(take));
    const status: VariantStatus = exact
      ? { kind: "correct" }
      : owner !== undefined
        ? { kind: "conflict", owner }
        : !/\s/.test(take) && [...take].length <= 2
          ? { kind: "short" }
          : { kind: "new" };
    groups.set(key, { text: take, count: 1, status });
  }
  return [...groups.values()].sort((a, b) => b.count - a.count);
}

/** Split `text` into parts, marking every occurrence of `term` as written. */
export function splitByTerm(text: string, term: string): { text: string; hit: boolean }[] {
  if (!term) return [{ text, hit: false }];
  const escaped = term.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  return text
    .split(new RegExp(`(${escaped})`, "g"))
    .filter(Boolean)
    .map((part) => ({ text: part, hit: part === term }));
}
