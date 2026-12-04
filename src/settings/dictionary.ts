/** A plain term (hotword) or a term with the spoken forms it replaces, as stored in config.json. */
export type DictionaryEntry = string | { term: string; sounds_like?: string[] };

export const entryTerm = (entry: DictionaryEntry) => (typeof entry === "string" ? entry : entry.term);
export const entrySoundsLike = (entry: DictionaryEntry) =>
  typeof entry === "string" ? [] : (entry.sounds_like ?? []);

/** Remove punctuation and whitespace at both ends; the model often ends a lone word with a period. */
export const cleanTake = (text: string) => text.replace(/^[\p{P}\s]+|[\p{P}\s]+$/gu, "");

/**
 * Comparison key with the matching rules of spoken forms (ADR 0012): any case, and spaces,
 * hyphens or nothing between words count as equal.
 */
export const variantKey = (text: string) => text.toLowerCase().replace(/[\s-]+/g, "");

export type VariantStatus =
  | { kind: "new" }
  | { kind: "correct" }
  | { kind: "saved" }
  | { kind: "conflict"; owner: string };

export type Variant = { key: string; text: string; count: number; checked: boolean; status: VariantStatus };

/** Group the takes of a term into variants and classify each against the dictionary. */
export function groupTakes(takes: string[], term: string, dictionary: DictionaryEntry[]): Variant[] {
  const termKey = variantKey(term);
  const own = dictionary.find((e) => entryTerm(e) === term);
  const ownKeys = new Set((own ? entrySoundsLike(own) : []).map(variantKey));
  const owners = new Map<string, string>();
  for (const entry of dictionary) {
    if (entryTerm(entry) === term) continue;
    for (const form of [entryTerm(entry), ...entrySoundsLike(entry)]) owners.set(variantKey(form), entryTerm(entry));
  }

  const groups = new Map<string, Variant>();
  for (const take of takes.map(cleanTake).filter(Boolean)) {
    const key = variantKey(take);
    const group = groups.get(key);
    if (group) {
      group.count++;
      continue;
    }
    const owner = owners.get(key);
    const status: VariantStatus =
      key === termKey
        ? { kind: "correct" }
        : ownKeys.has(key)
          ? { kind: "saved" }
          : owner !== undefined
            ? { kind: "conflict", owner }
            : { kind: "new" };
    // A single short word like "x" or "in" is almost always an ordinary word.
    const short = !/\s/.test(take) && [...take].length <= 2;
    groups.set(key, { key, text: take, count: 1, checked: status.kind === "new" && !short, status });
  }
  return [...groups.values()].sort((a, b) => b.count - a.count);
}

/**
 * The dictionary with `spoken` added to `term`: merged into an existing entry without duplicates,
 * or appended as a new entry. With no spoken forms, a new term is added as a plain hotword.
 */
export function mergeEntry(dictionary: DictionaryEntry[], term: string, spoken: string[]): DictionaryEntry[] {
  const index = dictionary.findIndex((e) => entryTerm(e) === term);
  const existing = index >= 0 ? entrySoundsLike(dictionary[index]) : [];
  const merged = [...existing];
  for (const form of spoken) {
    if (!merged.some((m) => variantKey(m) === variantKey(form))) merged.push(form);
  }
  const entry: DictionaryEntry = merged.length ? { term, sounds_like: merged } : term;
  if (index < 0) return [...dictionary, entry];
  return dictionary.map((e, i) => (i === index ? entry : e));
}

/** Whether `text` contains `term`, ignoring case. */
export const containsTerm = (text: string, term: string) => text.toLowerCase().includes(term.toLowerCase());

/** Split `text` into parts, marking every occurrence of `term` (any case). */
export function splitByTerm(text: string, term: string): { text: string; hit: boolean }[] {
  if (!term) return [{ text, hit: false }];
  const escaped = term.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  return text
    .split(new RegExp(`(${escaped})`, "gi"))
    .filter(Boolean)
    .map((part) => ({ text: part, hit: part.toLowerCase() === term.toLowerCase() }));
}
