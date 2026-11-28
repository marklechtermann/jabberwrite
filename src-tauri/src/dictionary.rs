//! User dictionary: terms the recognizer should prefer, passed to
//! sherpa-onnx as hotwords (ADR 0011).

/// Upper bound to keep the per-recording context graph small.
pub const MAX_TERMS: usize = 500;
const MAX_TERM_CHARS: usize = 60;

/// sherpa-onnx separates phrases with `/` and reads words starting with `:`,
/// `#` or `@` as options; `#` and `@` are also not in the model's vocabulary.
const RESERVED: [char; 4] = ['/', ':', '#', '@'];

/// Trim a term and collapse inner whitespace; `Err` explains why it is invalid.
pub fn normalize_term(term: &str) -> Result<String, String> {
    let term = term.split_whitespace().collect::<Vec<_>>().join(" ");
    if term.is_empty() {
        return Err("A term cannot be empty.".into());
    }
    if term.chars().count() > MAX_TERM_CHARS {
        return Err(format!(
            "\"{term}\" is longer than {MAX_TERM_CHARS} characters."
        ));
    }
    if term.contains(RESERVED) {
        return Err(format!(
            "\"{term}\" contains / : # or @, which are not supported."
        ));
    }
    Ok(term)
}

/// Normalize a whole list: drops empty lines and duplicates, keeps the order.
pub fn normalize(terms: &[String]) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = Vec::new();
    for term in terms.iter().filter(|t| !t.trim().is_empty()) {
        let term = normalize_term(term)?;
        if !out.contains(&term) {
            out.push(term);
        }
    }
    if out.len() > MAX_TERMS {
        return Err(format!(
            "The dictionary can hold at most {MAX_TERMS} terms."
        ));
    }
    Ok(out)
}

/// The hotwords string for `create_stream_with_hotwords`. Invalid terms
/// (e.g. from a hand-edited config.json) are skipped, not passed on.
pub fn hotwords(terms: &[String]) -> String {
    terms
        .iter()
        .filter_map(|t| normalize_term(t).ok())
        .take(MAX_TERMS)
        .collect::<Vec<_>>()
        .join("/")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(terms: &[&str]) -> Vec<String> {
        terms.iter().map(|t| t.to_string()).collect()
    }

    #[test]
    fn normalizes_whitespace_and_duplicates() {
        let terms = strings(&["  Tauri ", "", "Claude   Code", "Tauri", "tauri"]);
        assert_eq!(
            normalize(&terms).unwrap(),
            strings(&["Tauri", "Claude Code", "tauri"])
        );
    }

    #[test]
    fn rejects_reserved_characters() {
        for term in ["a/b", "localhost:3000", "C#", "@user"] {
            assert!(normalize_term(term).is_err(), "{term}");
        }
        assert!(normalize_term("sherpa-onnx").is_ok());
    }

    #[test]
    fn rejects_too_many_terms() {
        let terms: Vec<String> = (0..=MAX_TERMS).map(|i| format!("term{i}")).collect();
        assert!(normalize(&terms).is_err());
    }

    #[test]
    fn hotwords_skip_invalid_terms() {
        let terms = strings(&["Jabberwrite", "a/b", " Claude  Code "]);
        assert_eq!(hotwords(&terms), "Jabberwrite/Claude Code");
    }
}
