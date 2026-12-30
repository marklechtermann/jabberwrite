//! Editing the dictionary from the settings window and the wizard (ADR 0012, 0014).

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;

use super::Entry;

/// Remove punctuation and whitespace at both ends; the model often ends a lone word with a period.
pub fn clean_take(text: &str) -> &str {
    static LEADING: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[\p{P}\s]+").unwrap());
    static TRAILING: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\p{P}\s]+$").unwrap());
    let start = LEADING.find(text).map_or(0, |m| m.end());
    let text = &text[start..];
    let end = TRAILING.find(text).map_or(text.len(), |m| m.start());
    &text[..end]
}

/// `text` without whitespace at the ends and with single spaces inside.
pub fn collapse(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Comparison key with the matching rules of spoken forms (ADR 0012): any case, and spaces,
/// hyphens or nothing between words count as equal.
pub fn variant_key(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .collect()
}

pub fn contains_form(forms: &[String], form: &str) -> bool {
    forms.iter().any(|f| variant_key(f) == variant_key(form))
}

/// Add `forms` to `list`, skipping empty ones and ones that match the same text as an earlier one.
pub fn add_forms<S: AsRef<str>>(
    list: &[String],
    forms: impl IntoIterator<Item = S>,
) -> Vec<String> {
    let mut out = list.to_vec();
    for form in forms {
        let form = collapse(form.as_ref());
        if !form.is_empty() && !contains_form(&out, &form) {
            out.push(form);
        }
    }
    out
}

/// "D space, p space,  die space" → ["D space", "p space", "die space"].
pub fn parse_forms(text: &str) -> Vec<String> {
    add_forms(&[], text.split([',', ';', '\n']))
}

pub fn format_forms(forms: &[String]) -> String {
    forms.join(", ")
}

/// The dictionary with the entry `original` (`None`: a new entry) replaced by `term` with exactly
/// `forms`. Fails if the change would clash with another entry.
pub fn upsert(
    dictionary: &[Entry],
    original: Option<&str>,
    term: &str,
    forms: &[String],
) -> Result<Vec<Entry>, String> {
    let term = collapse(term);
    if term.is_empty() {
        return Err("The correct spelling cannot be empty.".into());
    }
    let is_original = |e: &Entry| Some(e.term.as_str()) == original;
    let others = || dictionary.iter().filter(|e| !is_original(e));
    if others().any(|e| e.term == term) {
        return Err(format!(
            "\"{term}\" is already in the dictionary. Edit that entry instead."
        ));
    }
    for form in forms {
        if let Some(owner) = others().find(|e| contains_form(&e.sounds_like, form)) {
            return Err(format!(
                "\"{form}\" is already listed for \"{}\".",
                owner.term
            ));
        }
    }
    let entry = Entry {
        term,
        sounds_like: forms.to_vec(),
    };
    let mut updated = dictionary.to_vec();
    match dictionary.iter().position(is_original) {
        Some(i) => updated[i] = entry,
        None => updated.push(entry),
    }
    Ok(updated)
}

/// The dictionary with `form` added as something `term` is recognized as; creates the entry if
/// needed. Fails if the change would clash with another entry.
pub fn add_correction(dictionary: &[Entry], form: &str, term: &str) -> Result<Vec<Entry>, String> {
    let name = collapse(term);
    let entry = dictionary.iter().find(|e| e.term == name);
    let existing = entry.map_or(&[][..], |e| &e.sounds_like);
    let forms = add_forms(existing, [clean_take(form)]);
    upsert(dictionary, entry.map(|e| e.term.as_str()), term, &forms)
}

#[derive(Clone, Debug, PartialEq)]
pub enum VariantStatus {
    /// Will be added as a spoken form.
    New,
    /// Written exactly like the term: nothing to fix.
    Correct,
    /// Single word of at most 2 characters: almost always an ordinary word, left out.
    Short,
    /// Already a spoken form of another term.
    Conflict { owner: String },
}

/// Something the recognizer wrote for a term, and how often.
#[derive(Clone, Debug, PartialEq)]
pub struct Variant {
    pub text: String,
    pub count: usize,
    pub status: VariantStatus,
}

/// Group the takes of a term into variants and classify each against the rest of the dictionary
/// (`original` is the entry being trained, if any). Only a take written exactly like the term is
/// correct; "D Space" for "dSPACE" still needs a spoken form.
pub fn group_takes<S: AsRef<str>>(
    takes: &[S],
    term: &str,
    dictionary: &[Entry],
    original: Option<&str>,
) -> Vec<Variant> {
    let term = collapse(term);
    let mut owners = HashMap::new();
    for entry in dictionary {
        if Some(entry.term.as_str()) == original {
            continue;
        }
        // Another term itself: replacing it would break that term.
        for form in std::iter::once(&entry.term).chain(&entry.sounds_like) {
            owners.insert(variant_key(form), entry.term.clone());
        }
    }

    let mut variants: Vec<(String, Variant)> = Vec::new();
    for take in takes {
        let take = collapse(clean_take(take.as_ref()));
        if take.is_empty() {
            continue;
        }
        let exact = take == term;
        let key = if exact {
            format!("={take}")
        } else {
            variant_key(&take)
        };
        if let Some((_, variant)) = variants.iter_mut().find(|(k, _)| *k == key) {
            variant.count += 1;
            continue;
        }
        let status = if exact {
            VariantStatus::Correct
        } else if let Some(owner) = owners.get(&variant_key(&take)) {
            VariantStatus::Conflict {
                owner: owner.clone(),
            }
        } else if !take.contains(' ') && take.chars().count() <= 2 {
            VariantStatus::Short
        } else {
            VariantStatus::New
        };
        let variant = Variant {
            text: take,
            count: 1,
            status,
        };
        variants.push((key, variant));
    }
    variants.sort_by_key(|(_, v)| std::cmp::Reverse(v.count));
    variants.into_iter().map(|(_, v)| v).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(term: &str, forms: &[&str]) -> Entry {
        Entry {
            term: term.into(),
            sounds_like: forms.iter().map(|f| f.to_string()).collect(),
        }
    }

    fn strings(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn takes_lose_punctuation_at_the_ends_only() {
        assert_eq!(clean_take(" „Engine X.“ "), "Engine X");
        assert_eq!(clean_take("node.js!"), "node.js");
        assert_eq!(clean_take("…"), "");
        assert_eq!(clean_take("Über"), "Über");
    }

    #[test]
    fn forms_are_split_and_deduplicated() {
        assert_eq!(
            parse_forms("D space, p  space;d-Space\n, die space,"),
            ["D space", "p space", "die space"]
        );
        assert_eq!(
            add_forms(&strings(&["engine x"]), ["Engine-X", "engine ex"]),
            ["engine x", "engine ex"]
        );
        assert_eq!(format_forms(&strings(&["a b", "c"])), "a b, c");
    }

    #[test]
    fn upsert_adds_replaces_and_keeps_the_order() {
        let dictionary = [entry("nginx", &["engine x"]), entry("Tauri", &[])];
        let added = upsert(&dictionary, None, " d SPACE ", &strings(&["the space"])).unwrap();
        assert_eq!(added[2], entry("d SPACE", &["the space"]));
        let renamed = upsert(&dictionary, Some("nginx"), "NGINX", &[]).unwrap();
        assert_eq!(renamed, [entry("NGINX", &[]), entry("Tauri", &[])]);
    }

    #[test]
    fn upsert_refuses_clashes() {
        let dictionary = [entry("nginx", &["engine x"]), entry("Tauri", &[])];
        let error = |original, term, forms: &[&str]| {
            upsert(&dictionary, original, term, &strings(forms)).unwrap_err()
        };
        assert_eq!(
            error(None, "  ", &[]),
            "The correct spelling cannot be empty."
        );
        assert_eq!(
            error(None, "Tauri", &[]),
            "\"Tauri\" is already in the dictionary. Edit that entry instead."
        );
        assert_eq!(
            error(Some("Tauri"), "Tauri", &["Engine-X"]),
            "\"Engine-X\" is already listed for \"nginx\"."
        );
    }

    #[test]
    fn corrections_extend_or_create_an_entry() {
        let dictionary = [entry("nginx", &["engine x"])];
        assert_eq!(
            add_correction(&dictionary, "Engine ex.", "nginx").unwrap(),
            [entry("nginx", &["engine x", "Engine ex"])]
        );
        assert_eq!(
            add_correction(&dictionary, "the space", "dSPACE").unwrap()[1],
            entry("dSPACE", &["the space"])
        );
        assert!(add_correction(&dictionary, "engine x", "Tauri").is_err());
    }

    #[test]
    fn takes_are_grouped_and_classified() {
        let dictionary = [entry("nginx", &["engine x"]), entry("dSPACE", &["old"])];
        let takes = [
            "D space.", "dSPACE", "d-space", "Engine X", "D", "Nginx", "", "old",
        ];
        let variants = group_takes(&takes, "dSPACE", &dictionary, Some("dSPACE"));
        let found: Vec<_> = variants
            .iter()
            .map(|v| (v.text.as_str(), v.count, v.status.clone()))
            .collect();
        let nginx = VariantStatus::Conflict {
            owner: "nginx".into(),
        };
        assert_eq!(
            found,
            [
                ("D space", 2, VariantStatus::New),
                ("dSPACE", 1, VariantStatus::Correct),
                ("Engine X", 1, nginx.clone()),
                ("D", 1, VariantStatus::Short),
                ("Nginx", 1, nginx),
                ("old", 1, VariantStatus::New),
            ]
        );
    }
}
