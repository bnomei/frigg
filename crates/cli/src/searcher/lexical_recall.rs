//! Broad lexical recall tokenization for hybrid search widening passes.
//!
//! Derives a bounded alternation regex from query terms so the lexical channel can seed graph and
//! path-witness channels without requiring exact full-string matches.

use std::collections::BTreeSet;

use regex::escape;

use super::{HYBRID_LEXICAL_RECALL_MAX_TOKENS, HYBRID_LEXICAL_RECALL_MIN_TOKEN_LEN};

pub(super) fn build_hybrid_lexical_recall_regex(query_text: &str) -> Option<String> {
    build_hybrid_lexical_recall_regex_from_terms(&hybrid_lexical_recall_tokens(query_text))
}

pub(in crate::searcher) fn build_hybrid_lexical_recall_regex_from_terms(
    terms: &[String],
) -> Option<String> {
    if terms.is_empty() {
        return None;
    }

    let token_pattern = terms
        .iter()
        .take(HYBRID_LEXICAL_RECALL_MAX_TOKENS)
        .map(|token| escape(token))
        .collect::<Vec<_>>()
        .join("|");
    if token_pattern.is_empty() {
        return None;
    }

    Some(format!(r"(?i)\b(?:{token_pattern})\b"))
}

pub(super) fn hybrid_lexical_recall_tokens(query_text: &str) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut tokens = Vec::new();
    let mut current = String::new();

    for ch in query_text.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            current.push(ch.to_ascii_lowercase());
            continue;
        }

        if let Some(token) = normalize_hybrid_recall_token(&current)
            && seen.insert(token.clone())
        {
            tokens.push(token);
            current.clear();
        } else {
            current.clear();
        }
    }
    if let Some(token) = normalize_hybrid_recall_token(&current)
        && seen.insert(token.clone())
    {
        tokens.push(token);
    }

    tokens
}

/// Words of a question that are written like names in code, such as `load_config` or `LoadConfig`,
/// in their order.
pub(super) fn code_names(query_text: &str) -> Vec<&str> {
    let mut seen = BTreeSet::new();
    let is_code_name = |word: &str| {
        word.len() >= HYBRID_LEXICAL_RECALL_MIN_TOKEN_LEN
            && (word.trim_matches('_').contains('_')
                || word
                    .as_bytes()
                    .windows(2)
                    .any(|pair| pair[0].is_ascii_lowercase() && pair[1].is_ascii_uppercase()))
    };
    query_text
        .split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_')
        .filter(|word| is_code_name(word) && seen.insert(*word))
        .take(HYBRID_LEXICAL_RECALL_MAX_TOKENS)
        .collect()
}

pub(super) fn normalize_hybrid_recall_token(token: &str) -> Option<String> {
    if token.len() < HYBRID_LEXICAL_RECALL_MIN_TOKEN_LEN {
        return None;
    }

    let token = token.trim().to_ascii_lowercase();
    if token.is_empty() || is_low_signal_hybrid_recall_token(&token) {
        return None;
    }

    Some(token)
}

/// Whether `normalize_hybrid_recall_token` keeps a token that is already trimmed and in lower case.
pub(super) fn is_hybrid_recall_token(token: &str) -> bool {
    token.len() >= HYBRID_LEXICAL_RECALL_MIN_TOKEN_LEN && !is_low_signal_hybrid_recall_token(token)
}

fn is_low_signal_hybrid_recall_token(token: &str) -> bool {
    matches!(
        token,
        "about"
            | "does"
            | "from"
            | "frigg"
            | "into"
            | "that"
            | "these"
            | "this"
            | "those"
            | "turn"
            | "what"
            | "when"
            | "where"
            | "which"
    )
}
