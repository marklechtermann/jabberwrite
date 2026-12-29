//! User dictionary, applied to the recognized text: spoken forms are replaced
//! by their term (ADR 0012), then words that sound like a term (ADR 0016).
//! Optionally, entries without a spoken form are also passed to sherpa-onnx
//! as hotwords (ADR 0011).

pub mod edit;

use regex::{NoExpand, Regex, RegexBuilder};
use serde::{Deserialize, Serialize};

/// Upper bound to keep the per-recording context graph small.
pub const MAX_TERMS: usize = 500;
const MAX_TERM_CHARS: usize = 60;
const MAX_SOUNDS_LIKE: usize = 30;

/// sherpa-onnx separates phrases with `/` and reads words starting with `:`,
/// `#` or `@` as options; `#` and `@` are also not in the model's vocabulary.
const RESERVED: [char; 4] = ['/', ':', '#', '@'];

/// One dictionary entry. In `config.json` an entry without `sounds_like` is
/// written as a plain string, so older config files stay valid.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(from = "EntryRepr", into = "EntryRepr")]
pub struct Entry {
    /// How the term should appear in the text, e.g. "nginx".
    pub term: String,
    /// How the recognizer writes the term when spoken, e.g. "engine x".
    /// Only needed when that does not sound like the term is written.
    pub sounds_like: Vec<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum EntryRepr {
    Term(String),
    Full {
        term: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        sounds_like: Vec<String>,
    },
}

impl From<EntryRepr> for Entry {
    fn from(repr: EntryRepr) -> Self {
        match repr {
            EntryRepr::Term(term) => Entry::new(&term),
            EntryRepr::Full { term, sounds_like } => Entry { term, sounds_like },
        }
    }
}

impl From<Entry> for EntryRepr {
    fn from(entry: Entry) -> Self {
        if entry.sounds_like.is_empty() {
            EntryRepr::Term(entry.term)
        } else {
            EntryRepr::Full {
                term: entry.term,
                sounds_like: entry.sounds_like,
            }
        }
    }
}

impl Entry {
    pub fn new(term: &str) -> Entry {
        Entry {
            term: term.to_string(),
            sounds_like: Vec::new(),
        }
    }

    fn is_hotword(&self) -> bool {
        self.sounds_like.is_empty() && !self.term.contains(RESERVED)
    }
}

fn collapse(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Spoken forms that match the same text: any case, and spaces, hyphens or
/// nothing between words ("D Space", "d-space", "DSpace").
fn key(spoken: &str) -> String {
    spoken
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .flat_map(char::to_lowercase)
        .collect()
}

fn check_length(text: &str) -> Result<(), String> {
    if text.chars().count() > MAX_TERM_CHARS {
        return Err(format!(
            "\"{text}\" is longer than {MAX_TERM_CHARS} characters."
        ));
    }
    Ok(())
}

/// Trim and collapse whitespace in term and spoken forms; `Err` explains why
/// the entry is invalid.
pub fn normalize_entry(entry: &Entry) -> Result<Entry, String> {
    let term = collapse(&entry.term);
    if term.is_empty() {
        return Err("A term cannot be empty.".into());
    }
    check_length(&term)?;
    let mut sounds_like: Vec<String> = Vec::new();
    for spoken in entry.sounds_like.iter().map(|s| collapse(s)) {
        if spoken.is_empty() || sounds_like.iter().any(|s| key(s) == key(&spoken)) {
            continue;
        }
        check_length(&spoken)?;
        sounds_like.push(spoken);
    }
    if sounds_like.len() > MAX_SOUNDS_LIKE {
        return Err(format!(
            "\"{term}\" can have at most {MAX_SOUNDS_LIKE} spoken forms."
        ));
    }
    Ok(Entry { term, sounds_like })
}

/// Normalize a whole list: drops duplicate terms, keeps the order. A spoken
/// form may belong to only one term.
pub fn normalize(entries: &[Entry]) -> Result<Vec<Entry>, String> {
    let mut out: Vec<Entry> = Vec::new();
    for entry in entries.iter().filter(|e| !e.term.trim().is_empty()) {
        let entry = normalize_entry(entry)?;
        if out.iter().any(|e| e.term == entry.term) {
            continue;
        }
        for spoken in &entry.sounds_like {
            if let Some(other) = out
                .iter()
                .find(|e| e.sounds_like.iter().any(|s| key(s) == key(spoken)))
            {
                return Err(format!(
                    "\"{spoken}\" is already listed for \"{}\".",
                    other.term
                ));
            }
        }
        out.push(entry);
    }
    if out.len() > MAX_TERMS {
        return Err(format!(
            "The dictionary can hold at most {MAX_TERMS} terms."
        ));
    }
    Ok(out)
}

/// Whether any entry can be a hotword, which needs the slower beam search.
pub fn has_hotwords(entries: &[Entry]) -> bool {
    entries.iter().any(Entry::is_hotword)
}

/// The hotwords string for `create_stream_with_hotwords`. Invalid entries
/// (e.g. from a hand-edited config.json) are skipped, not passed on.
pub fn hotwords(entries: &[Entry]) -> String {
    entries
        .iter()
        .filter(|e| e.is_hotword())
        .filter_map(|e| normalize_entry(e).ok())
        .take(MAX_TERMS)
        .map(|e| e.term)
        .collect::<Vec<_>>()
        .join("/")
}

/// Pattern for a spoken form: whole words, any case, and words separated by
/// spaces, hyphens or nothing ("engine x" matches "Engine-X" and "EngineX").
fn pattern(spoken: &str) -> Option<Regex> {
    let words: Vec<String> = spoken
        .split(|c: char| c.is_whitespace() || c == '-')
        .filter(|w| !w.is_empty())
        .map(regex::escape)
        .collect();
    if words.is_empty() {
        return None;
    }
    let body = words.join(r"[\s\-]*");
    // \b only makes sense next to a word character; a spoken form may also
    // start or end with punctuation.
    let is_word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    let start = if is_word(spoken.trim().chars().next()) {
        r"\b"
    } else {
        ""
    };
    let end = if is_word(spoken.trim().chars().last()) {
        r"\b"
    } else {
        ""
    };
    RegexBuilder::new(&format!("{start}(?:{body}){end}"))
        .case_insensitive(true)
        .build()
        .ok()
}

/// Correct recognized text: first the spoken forms, then words that sound
/// like a term.
pub fn apply(text: &str, entries: &[Entry]) -> String {
    let terms: Vec<&str> = entries.iter().map(|e| e.term.as_str()).collect();
    crate::sound::apply(&replace_spoken_forms(text, entries), &terms)
}

/// Terms without a spoken form that are too short to be found by sound and,
/// if `hotwords` are enabled, cannot be one: they do nothing.
pub fn without_effect(entries: &[Entry], hotwords: bool) -> Vec<String> {
    entries
        .iter()
        .filter(|e| e.sounds_like.is_empty() && !crate::sound::matchable(&e.term))
        .filter(|e| !(hotwords && e.is_hotword()))
        .map(|e| e.term.clone())
        .collect()
}

/// Replace every spoken form with its term. Longer spoken forms go first, so
/// "engine x plus" wins over "engine x".
fn replace_spoken_forms(text: &str, entries: &[Entry]) -> String {
    let mut rules: Vec<(&str, &str)> = entries
        .iter()
        .flat_map(|e| e.sounds_like.iter().map(|s| (s.as_str(), e.term.as_str())))
        .collect();
    if rules.is_empty() {
        return text.to_string();
    }
    rules.sort_by_key(|(spoken, _)| std::cmp::Reverse(spoken.chars().count()));
    let mut text = text.to_string();
    for (spoken, term) in rules {
        if let Some(re) = pattern(spoken) {
            text = re.replace_all(&text, NoExpand(term)).into_owned();
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entries(terms: &[&str]) -> Vec<Entry> {
        terms.iter().map(|t| Entry::new(t)).collect()
    }

    fn spoken(term: &str, sounds_like: &[&str]) -> Entry {
        Entry {
            term: term.into(),
            sounds_like: sounds_like.iter().map(|s| s.to_string()).collect(),
        }
    }

    #[test]
    fn normalizes_whitespace_and_duplicates() {
        let list = entries(&["  Tauri ", "", "Claude   Code", "Tauri", "tauri"]);
        assert_eq!(
            normalize(&list).unwrap(),
            entries(&["Tauri", "Claude Code", "tauri"])
        );
    }

    #[test]
    fn normalizes_spoken_forms() {
        let entry = spoken(
            " nginx ",
            &["engine  x", "", "Engine X", "engine-x", "engine y"],
        );
        assert_eq!(
            normalize_entry(&entry).unwrap(),
            spoken("nginx", &["engine x", "engine y"])
        );
    }

    #[test]
    fn one_spoken_form_belongs_to_one_term() {
        let list = vec![
            spoken("dSPACE", &["D Space"]),
            spoken("Despace", &["d-space"]),
        ];
        assert_eq!(
            normalize(&list).unwrap_err(),
            "\"d-space\" is already listed for \"dSPACE\"."
        );
    }

    #[test]
    fn several_spoken_forms_for_one_term() {
        let list = vec![spoken("dSPACE", &["D space", "p space", "die space"])];
        assert_eq!(
            apply("Wir nutzen die space und P Space und D-Space.", &list),
            "Wir nutzen dSPACE und dSPACE und dSPACE."
        );
    }

    #[test]
    fn case_variant_of_the_term_is_a_spoken_form() {
        let list = vec![spoken("dSPACE", &["dspace"])];
        assert_eq!(apply("DSpace and dspace", &list), "dSPACE and dSPACE");
    }

    #[test]
    fn terms_with_reserved_characters_are_no_hotwords() {
        for term in ["C#", "a/b", "x:2", "@user"] {
            assert!(normalize_entry(&Entry::new(term)).is_ok(), "{term}");
            assert!(!has_hotwords(&entries(&[term])), "{term}");
            assert_eq!(hotwords(&entries(&[term, "Tauri"])), "Tauri");
        }
    }

    #[test]
    fn corrects_by_spoken_form_and_by_sound() {
        let list = [spoken("nginx", &["engine x"]), Entry::new("Supabase")];
        assert_eq!(
            apply("Starte Engine X und Superbase.", &list),
            "Starte nginx und Supabase."
        );
    }

    #[test]
    fn finds_terms_without_effect() {
        let list = [
            Entry::new("C#"),
            Entry::new("Vue"),
            spoken("Go", &["Goh"]),
            Entry::new("Tauri"),
        ];
        assert_eq!(without_effect(&list, false), ["C#", "Vue"]);
        assert_eq!(without_effect(&list, true), ["C#"]);
    }

    #[test]
    fn rejects_too_many_terms() {
        let list: Vec<Entry> = (0..=MAX_TERMS)
            .map(|i| Entry::new(&format!("term{i}")))
            .collect();
        assert!(normalize(&list).is_err());
    }

    #[test]
    fn hotwords_skip_invalid_and_spoken_entries() {
        let list = vec![
            Entry::new("Jabberwrite"),
            Entry::new("a/b"),
            Entry::new(" Claude  Code "),
            spoken("nginx", &["engine x"]),
        ];
        assert_eq!(hotwords(&list), "Jabberwrite/Claude Code");
    }

    #[test]
    fn spoken_forms_are_no_hotwords() {
        assert!(!has_hotwords(&[]));
        assert!(!has_hotwords(&[spoken("nginx", &["engine x"])]));
        assert!(has_hotwords(&[
            spoken("nginx", &["engine x"]),
            Entry::new("Tauri")
        ]));
    }

    #[test]
    fn replaces_spoken_forms() {
        let list = vec![spoken("nginx", &["engine x"])];
        assert_eq!(
            apply(
                "engine x, Engine X, engine-x und EngineX bei engine x.",
                &list
            ),
            "nginx, nginx, nginx und nginx bei nginx."
        );
        assert_eq!(apply("engine x engine x", &list), "nginx nginx");
    }

    #[test]
    fn replaces_whole_words_only() {
        let list = vec![spoken("nginx", &["engine x"])];
        assert_eq!(apply("engine xs", &list), "engine xs");
        assert_eq!(apply("big engine xx", &list), "big engine xx");
    }

    #[test]
    fn longer_spoken_forms_win() {
        let list = vec![
            spoken("nginx", &["engine x"]),
            spoken("nginx Plus", &["engine x plus"]),
        ];
        assert_eq!(apply("Mit engine x plus.", &list), "Mit nginx Plus.");
    }

    #[test]
    fn term_containing_its_spoken_form() {
        let list = vec![spoken("engine x Pro", &["engine x"])];
        assert_eq!(apply("Mit engine x.", &list), "Mit engine x Pro.");
    }

    #[test]
    fn replacement_is_literal() {
        let list = vec![spoken("$1 C#", &["dollar one"])];
        assert_eq!(apply("say dollar one", &list), "say $1 C#");
    }

    #[test]
    fn config_accepts_strings_and_objects() {
        let json = r#"["Tauri", {"term": "nginx", "sounds_like": ["engine x"]}, {"term": "Vite"}]"#;
        let list: Vec<Entry> = serde_json::from_str(json).unwrap();
        assert_eq!(
            list,
            vec![
                Entry::new("Tauri"),
                spoken("nginx", &["engine x"]),
                Entry::new("Vite")
            ]
        );
        assert_eq!(
            serde_json::to_string(&list).unwrap(),
            r#"["Tauri",{"term":"nginx","sounds_like":["engine x"]},"Vite"]"#
        );
    }
}
