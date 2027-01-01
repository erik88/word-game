use std::collections::HashSet;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

/// Embedded default Swedish word list.
pub const DEFAULT_WORDS_SV: &str = include_str!("../assets/words_sv.txt");

/// Minimum number of unique words required to form a 5x5 board.
pub const MIN_WORDS: usize = 25;

#[derive(Debug)]
pub enum WordError {
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    InvalidJson(serde_json::Error),
    TooFewWords {
        found: usize,
        required: usize,
    },
}

impl fmt::Display for WordError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WordError::Io { path, source } => {
                write!(f, "Kunde inte läsa ordlista '{}': {}", path.display(), source)
            }
            WordError::InvalidJson(err) => {
                write!(f, "Ogiltig JSON-ordlista: {err}")
            }
            WordError::TooFewWords { found, required } => {
                write!(
                    f,
                    "Ordlistan innehåller bara {found} unika ord, minst {required} krävs."
                )
            }
        }
    }
}

impl std::error::Error for WordError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            WordError::Io { source, .. } => Some(source),
            WordError::InvalidJson(err) => Some(err),
            WordError::TooFewWords { .. } => None,
        }
    }
}

/// Loads either the external word list at `path` or the embedded default Swedish word list.
pub fn load_words(path: Option<&Path>) -> Result<Vec<String>, WordError> {
    match path {
        Some(p) => load_words_from_path(p),
        None => load_default_words(),
    }
}

/// Loads and validates the embedded default Swedish word list.
pub fn load_default_words() -> Result<Vec<String>, WordError> {
    parse_word_list(DEFAULT_WORDS_SV)
}

/// Loads and validates an external word list file (plain text or JSON array of strings).
pub fn load_words_from_path(path: &Path) -> Result<Vec<String>, WordError> {
    let raw = fs::read_to_string(path).map_err(|source| WordError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    parse_word_list(&raw)
}

/// Parses a word list from either a JSON array of strings or newline-delimited plain text.
///
/// - Trims whitespace on every entry
/// - In plain text mode, ignores empty lines and lines starting with `#`
/// - Deduplicates case-insensitively while preserving the first occurrence's casing
/// - Ensures at least [`MIN_WORDS`] (25) unique words exist
pub fn parse_word_list(raw: &str) -> Result<Vec<String>, WordError> {
    let content = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let trimmed = content.trim();

    let candidates: Vec<String> = if trimmed.starts_with('[') {
        serde_json::from_str::<Vec<String>>(trimmed).map_err(WordError::InvalidJson)?
    } else {
        content
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
            .map(ToOwned::to_owned)
            .collect()
    };

    let mut seen = HashSet::with_capacity(candidates.len());
    let mut unique = Vec::with_capacity(candidates.len());

    for word in candidates {
        let cleaned = word.trim();
        if cleaned.is_empty() {
            continue;
        }
        let key = cleaned.to_lowercase();
        if seen.insert(key) {
            unique.push(cleaned.to_owned());
        }
    }

    if unique.len() < MIN_WORDS {
        return Err(WordError::TooFewWords {
            found: unique.len(),
            required: MIN_WORDS,
        });
    }

    Ok(unique)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::env;
    use uuid::Uuid;

    fn sample_words(count: usize) -> Vec<String> {
        (1..=count).map(|i| format!("ord{i}")).collect()
    }

    #[test]
    fn default_swedish_word_list_loads_and_has_enough_words() {
        let words = load_default_words().expect("embedded word list should load");
        assert!(words.len() >= MIN_WORDS);
        assert!(words.iter().any(|w| w == "Sverige"));
        assert!(words.iter().any(|w| w == "köttbulle"));
    }

    #[test]
    fn plain_text_deduplicates_case_insensitively_and_ignores_comments() {
        let mut lines = vec![
            "# Kommentar".to_string(),
            "   # Indenterad kommentar".to_string(),
            "".to_string(),
            "  Sverige  ".to_string(),
            "sverige".to_string(),
            "SVERIGE".to_string(),
            "Åska".to_string(),
            "åska".to_string(),
        ];
        lines.extend(sample_words(23));

        let raw = lines.join("\n");
        let parsed = parse_word_list(&raw).expect("valid plain text word list");

        assert_eq!(parsed.len(), 25);
        assert_eq!(parsed[0], "Sverige");
        assert_eq!(parsed[1], "Åska");
    }

    #[test]
    fn json_array_word_list_loads_and_deduplicates() {
        let mut items = vec![
            "  Kaffe ".to_string(),
            "kaffe".to_string(),
            "   ".to_string(),
            "Äpple".to_string(),
            "äpple".to_string(),
        ];
        items.extend(sample_words(23));

        let json = serde_json::to_string(&items).expect("serialize");
        let parsed = parse_word_list(&json).expect("valid json word list");

        assert_eq!(parsed.len(), 25);
        assert_eq!(parsed[0], "Kaffe");
        assert_eq!(parsed[1], "Äpple");
    }

    #[test]
    fn rejects_fewer_than_25_unique_words() {
        let raw = (1..=24)
            .map(|i| format!("ord{i}"))
            .chain(std::iter::once("ORD1".to_string()))
            .collect::<Vec<_>>()
            .join("\n");

        let err = parse_word_list(&raw).expect_err("should fail with < 25 unique words");
        match err {
            WordError::TooFewWords { found, required } => {
                assert_eq!(found, 24);
                assert_eq!(required, 25);
            }
            other => panic!("unexpected error: {other:?}"),
        }
    }

    #[test]
    fn rejects_malformed_json_word_list() {
        let err = parse_word_list("[\"ett\", \"två\"").expect_err("should fail on malformed JSON");
        assert!(matches!(err, WordError::InvalidJson(_)));
    }

    #[test]
    fn loads_external_files_from_disk() {
        let dir = env::temp_dir();
        let txt_path = dir.join(format!("ordspel_words_{}.txt", Uuid::new_v4()));
        let json_path = dir.join(format!("ordspel_words_{}.json", Uuid::new_v4()));

        let words = sample_words(30);
        fs::write(&txt_path, format!("# test\n{}\n", words.join("\n"))).expect("write txt");
        fs::write(
            &json_path,
            serde_json::to_string(&words).expect("serialize json"),
        )
        .expect("write json");

        let loaded_txt = load_words(Some(&txt_path)).expect("load txt");
        let loaded_json = load_words(Some(&json_path)).expect("load json");

        let _ = fs::remove_file(&txt_path);
        let _ = fs::remove_file(&json_path);

        assert_eq!(loaded_txt.len(), 30);
        assert_eq!(loaded_json.len(), 30);
    }
}
