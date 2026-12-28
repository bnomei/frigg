//! Identifier tokenization helpers for hybrid query and excerpt overlap.
//!
//! Splits camelCase, snake_case, and path stems into normalized tokens shared by lexical recall,
//! path-witness scoring, and semantic retention.

pub(super) fn hybrid_identifier_tokens(raw: &str) -> Vec<String> {
    identifier_words(raw)
        .filter(|word| word.len() >= 2)
        .map(str::to_ascii_lowercase)
        .collect()
}

/// The parts of `raw` between other characters than ASCII letters and digits, and between a small
/// and a capital letter. Some are empty.
pub(in crate::searcher) fn identifier_words(raw: &str) -> impl Iterator<Item = &str> {
    raw.split(|ch: char| !ch.is_ascii_alphanumeric())
        .flat_map(|word| {
            let mut rest = Some(word);
            std::iter::from_fn(move || {
                let word = rest?;
                let bytes = word.as_bytes();
                let end = (1..bytes.len()).find(|&index| {
                    bytes[index].is_ascii_uppercase() && bytes[index - 1].is_ascii_lowercase()
                });
                let (first, after) = word.split_at(end.unwrap_or(word.len()));
                rest = end.map(|_| after);
                Some(first)
            })
        })
}

pub(super) fn normalize_runtime_anchor_test_stem(stem: &str) -> String {
    let normalized = stem.trim().to_ascii_lowercase();
    normalized
        .strip_prefix("test_")
        .or_else(|| normalized.strip_prefix("tests_"))
        .or_else(|| normalized.strip_suffix("_test"))
        .or_else(|| normalized.strip_suffix("_tests"))
        .unwrap_or(normalized.as_str())
        .to_owned()
}
