//! Finds dictionary terms that were recognized under a different spelling,
//! by comparing how words sound (ADR 0016).
//!
//! Every word gets a rough key in which spellings that sound alike in German
//! and English are equal ("Taury" and "Tauri", "Super Base" and "Supabase").
//! Short terms must match their key exactly; only long ones may differ a
//! little, because a small difference makes a different word in a short one.

/// Terms with a shorter key are never matched by sound: too many ordinary
/// words are that close ("wie" and "Vue").
const MIN_KEY: usize = 4;
/// Keys from this length on may differ a little.
const MIN_FUZZY_KEY: usize = 7;
/// Joining ordinary words easily gives the sound of a short term ("with the"
/// and "Vite"), so more words than the term has need a key this long.
const MIN_JOINED_KEY: usize = 6;
/// Up to this length, different case alone is no reason to replace a word:
/// "rest" is rarely meant as "REST".
const MAX_CASE_SENSITIVE: usize = 4;
/// Share of a long key that may differ.
const MAX_DIFFERENCE: f32 = 0.15;
/// Longest group of recognized words compared with one term.
const MAX_GROUP: usize = 5;

/// The term can be found by sound; false if it is too short.
pub fn matchable(term: &str) -> bool {
    Term::new(term).is_some()
}

/// Replace words that sound like one of `terms` with that term.
pub fn apply(text: &str, terms: &[&str]) -> String {
    let terms: Vec<Term> = terms.iter().filter_map(|t| Term::new(t)).collect();
    if terms.is_empty() {
        return text.to_string();
    }
    let words = words(text);
    let mut matches: Vec<Match> = Vec::new();
    for first in 0..words.len() {
        for last in first..words.len().min(first + MAX_GROUP) {
            if last > first && !joinable(&text[words[last - 1].1..words[last].0]) {
                break;
            }
            let group = &text[words[first].0..words[last].1];
            let sound = Sound::new(group);
            let count = last - first + 1;
            for term in terms.iter().filter(|t| count <= t.words + 1) {
                if let Some(score) = term.score(group, count, &sound) {
                    matches.push(Match {
                        first,
                        last,
                        score,
                        term: term.text,
                    });
                }
            }
        }
    }
    // Best match first, so "a unit test" does not swallow the "a"; of equally
    // good ones the longest.
    matches.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then((b.last - b.first).cmp(&(a.last - a.first)))
    });
    let mut taken = vec![false; words.len()];
    let mut chosen: Vec<Match> = Vec::new();
    for m in matches {
        if taken[m.first..=m.last].iter().any(|t| *t) {
            continue;
        }
        taken[m.first..=m.last].fill(true);
        chosen.push(m);
    }
    chosen.sort_by_key(|m| m.first);

    let mut out = String::with_capacity(text.len());
    let mut end = 0;
    for m in chosen {
        out.push_str(&text[end..words[m.first].0]);
        out.push_str(m.term);
        end = words[m.last].1;
    }
    out.push_str(&text[end..]);
    out
}

/// The words `first..=last` of the text sound like `term`.
struct Match<'a> {
    first: usize,
    last: usize,
    score: f32,
    term: &'a str,
}

struct Term<'a> {
    text: &'a str,
    words: usize,
    sound: Sound,
}

impl<'a> Term<'a> {
    fn new(text: &'a str) -> Option<Term<'a>> {
        let sound = Sound::new(text);
        // The text is compared from word to word, so a term that starts or
        // ends with a symbol ("C++") would get that symbol twice.
        let edge = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
        let usable = sound.key.len() >= MIN_KEY
            && edge(text.chars().next())
            && edge(text.chars().next_back());
        usable.then(|| Term {
            text,
            words: words(text).len(),
            sound,
        })
    }

    /// How well recognized words match, `None` if they do not. A term that is
    /// already written correctly scores highest, which protects it from
    /// being replaced by another one.
    fn score(&self, group: &str, words: usize, sound: &Sound) -> Option<f32> {
        if group == self.text {
            return Some(2.0);
        }
        let joined = words > self.words;
        if sound.key == self.sound.key {
            let only_case = group.to_lowercase() == self.text.to_lowercase()
                && group.chars().count() <= MAX_CASE_SENSITIVE;
            let too_short = joined && sound.key.len() < MIN_JOINED_KEY;
            return (!only_case && !too_short).then_some(1.0);
        }
        if joined {
            return None;
        }
        let (a, b) = (&self.sound.loose, &sound.loose);
        let longest = a.len().max(b.len());
        let allowed = (longest as f32 * MAX_DIFFERENCE) as usize;
        if a.len().min(b.len()) < MIN_FUZZY_KEY
            || a[0] != b[0]
            || a.len().abs_diff(b.len()) > allowed
            || self.sound.digits != sound.digits
            // An ending was added ("Repositorys"): a form of the term, which
            // replacing would undo.
            || (b.len() > a.len() && b.starts_with(a))
        {
            return None;
        }
        let distance = distance(a, b);
        // Same sound apart from voicing still ranks below an equal key.
        (distance <= allowed).then_some(0.99 - distance as f32 / longest as f32)
    }
}

/// Byte ranges of the words (runs of letters and digits) in `text`.
fn words(text: &str) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = Vec::new();
    let mut start = None;
    for (i, c) in text.char_indices() {
        match (c.is_alphanumeric(), start) {
            (true, None) => start = Some(i),
            (false, Some(s)) => {
                out.push((s, i));
                start = None;
            }
            _ => {}
        }
    }
    if let Some(s) = start {
        out.push((s, text.len()));
    }
    out
}

/// Words with this between them can belong to one term. A sentence end or a
/// comma separates them; the dot in "Node.js" does not.
fn joinable(gap: &str) -> bool {
    matches!(gap, " " | "-" | "." | "_")
}

struct Sound {
    /// Spellings that sound alike are equal.
    key: Vec<char>,
    /// `key` without the differences that recognition often confuses
    /// (b/p, d/t, g/k); only used for long terms.
    loose: Vec<char>,
    /// Digits must be equal: "GPT 4" is not "GPT 5".
    digits: String,
}

impl Sound {
    fn new(text: &str) -> Sound {
        let key = key(text);
        let mut loose: Vec<char> = key
            .iter()
            .map(|c| match c {
                'b' => 'p',
                'd' => 't',
                'g' => 'k',
                'S' | 'j' => 's',
                'A' => 'e',
                'W' => 'f',
                c => *c,
            })
            .collect();
        loose.dedup();
        if loose.len() > MIN_FUZZY_KEY && loose.last() == Some(&'e') {
            loose.pop();
        }
        Sound {
            digits: key.iter().filter(|c| c.is_ascii_digit()).collect(),
            key,
            loose,
        }
    }
}

/// Letter groups and the sound they stand for. Longer ones come first.
/// Capital letters are sounds without a letter of their own: `S` as in "sh",
/// `A` as in "ei"/"ai", `O` as in "eu"/"oi", `W` as in "white".
const GROUPS: [(&str, &str); 29] = [
    ("tsch", "S"),
    ("sch", "S"),
    ("sh", "S"),
    ("ch", "S"),
    ("dge", "S"),
    ("rge", "rS"),
    ("ph", "f"),
    ("th", "t"),
    ("wh", "W"),
    ("ck", "k"),
    ("qu", "kf"),
    ("tz", "s"),
    ("ts", "s"),
    ("ce", "se"),
    ("ci", "si"),
    ("cy", "si"),
    ("au", "o"),
    ("ou", "u"),
    ("oo", "u"),
    ("ee", "i"),
    ("ie", "i"),
    ("ea", "i"),
    ("ei", "A"),
    ("ai", "A"),
    ("ey", "A"),
    ("ay", "A"),
    ("eu", "O"),
    ("oi", "O"),
    ("oy", "O"),
];

fn is_vowel(c: char) -> bool {
    matches!(c, 'a' | 'e' | 'i' | 'o' | 'u' | 'y' | 'A' | 'O')
}

fn key(text: &str) -> Vec<char> {
    let letters: Vec<char> = text
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .map(fold)
        .collect();
    let mut out: Vec<char> = Vec::new();
    let mut i = 0;
    'letters: while i < letters.len() {
        for (from, to) in GROUPS {
            let n = from.len();
            if letters.len() >= i + n && from.chars().eq(letters[i..i + n].iter().copied()) {
                out.extend(to.chars());
                i += n;
                continue 'letters;
            }
        }
        let next = letters.get(i + 1).copied();
        // An unstressed "er" sounds like "a": "Superbase", "Supabase".
        if letters[i] == 'e'
            && next == Some('r')
            && !letters.get(i + 2).copied().is_some_and(is_vowel)
            && out.iter().copied().any(is_vowel)
        {
            out.push('a');
            i += 2;
            continue;
        }
        match letters[i] {
            'c' | 'q' => out.push('k'),
            'v' | 'w' => out.push('f'),
            'z' => out.push('s'),
            'x' => out.extend(['k', 's']),
            'y' => out.push('i'),
            // Only spoken at the start.
            'h' if !out.is_empty() => {}
            c => out.push(c),
        }
        i += 1;
    }
    // Double letters sound like one, but "GPT 11" is not "GPT 1".
    out.dedup_by(|a, b| a == b && !a.is_ascii_digit());
    out
}

/// A lowercase letter without its accent; German umlauts as they sound.
fn fold(c: char) -> char {
    match c {
        'à' | 'á' | 'â' | 'ã' | 'å' | 'ą' => 'a',
        'ä' | 'æ' | 'è' | 'é' | 'ê' | 'ë' | 'ę' | 'ě' => 'e',
        'ì' | 'í' | 'î' | 'ï' => 'i',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'œ' | 'ő' => 'o',
        'ù' | 'ú' | 'û' | 'ü' | 'ů' | 'ű' => 'u',
        'ç' | 'ß' | 'ś' | 'š' | 'ź' | 'ž' | 'ż' => 's',
        'ñ' | 'ń' | 'ň' => 'n',
        'ł' => 'l',
        'ř' => 'r',
        c => c,
    }
}

/// Number of sounds to insert, remove or replace to get from `a` to `b`.
fn distance(a: &[char], b: &[char]) -> usize {
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.iter().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let replace = diagonal + usize::from(x != y);
            diagonal = row[j + 1];
            row[j + 1] = replace.min(row[j] + 1).min(diagonal + 1);
        }
    }
    row[b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_spellings_that_sound_alike() {
        let cases = [
            ("Tauri", "Wir nutzen Taury.", "Wir nutzen Tauri."),
            ("Tauri", "Use Tori for it", "Use Tauri for it"),
            ("Supabase", "mit Superbase als DB", "mit Supabase als DB"),
            ("Supabase", "mit Super Base, bitte", "mit Supabase, bitte"),
            (
                "Merge-Konflikte",
                "löse die Merch-Konflikte.",
                "löse die Merge-Konflikte.",
            ),
            ("Endpoint", "Der Endpond liefert", "Der Endpoint liefert"),
            (
                "TypeScript",
                "the type script types",
                "the TypeScript types",
            ),
            ("Kubernetes", "auf Cubernetis läuft", "auf Kubernetes läuft"),
        ];
        for (term, text, expected) in cases {
            assert_eq!(apply(text, &[term]), expected);
        }
    }

    #[test]
    fn ordinary_words_stay() {
        let terms = ["Vite", "Vue", "Node", "Claude", "Commit", "Vercel", "Main"];
        let text = "Wie kommt die Note in die Cloud? Bitte mein Ferkel, wir gehen weiter.";
        assert_eq!(apply(text, &terms), text);
        let text =
            "Seinen Freunden: der Rest kommt with the wind, der Wind saust when supper was over.";
        assert_eq!(
            apply(text, &["REST", "Vite", "Tailwind", "Supabase", "Frontend"]),
            text
        );
    }

    #[test]
    fn does_not_swallow_neighbours() {
        assert_eq!(
            apply("add a unit test for it", &["Unit-Test"]),
            "add a Unit-Test for it"
        );
        assert_eq!(
            apply("Lass Claude Code laufen", &["Claude Code"]),
            "Lass Claude Code laufen"
        );
    }

    #[test]
    fn forms_of_a_term_stay() {
        let text = "alle Repositorys und Komponenten";
        assert_eq!(apply(text, &["Repository", "Komponente"]), text);
    }

    #[test]
    fn correct_terms_are_protected() {
        let text = "Supabase und Supabases";
        assert_eq!(apply(text, &["Supabases", "Supabase"]), text);
    }

    #[test]
    fn sentence_ends_separate_words() {
        let text = "Das ist super. Base ist da.";
        assert_eq!(apply(text, &["Supabase"]), text);
        assert_eq!(
            apply("mit Node JS bauen", &["Node.js"]),
            "mit Node.js bauen"
        );
    }

    #[test]
    fn digits_must_match() {
        let text = "nimm Parakeet 3 dafür";
        assert_eq!(apply(text, &["Parakeet 4"]), text);
        assert_eq!(
            apply("nimm Parakit 4 dafür", &["Parakeet 4"]),
            "nimm Parakeet 4 dafür"
        );
    }

    #[test]
    fn short_and_symbol_terms_are_skipped() {
        assert!(!matchable("C#"));
        assert!(!matchable("Vue"));
        assert!(matchable("Tauri"));
        assert_eq!(apply("in C geschrieben", &["C++"]), "in C geschrieben");
    }

    #[test]
    fn other_scripts_do_not_break() {
        let text = "Привет, это тест. Καλημέρα!";
        assert_eq!(apply(text, &["Tauri", "Привет"]), text);
    }
}
