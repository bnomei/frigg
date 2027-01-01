//! Bounded compilation of user regexes and line-local matching over whole-file buffers.
//! Required literals and trigram filters may reject candidates but never prove a match.

use std::borrow::Cow;

use memchr::memmem;
use regex::{Regex, RegexBuilder, bytes};
use regex_syntax::hir::{
    Capture, Class, ClassBytes, ClassBytesRange, ClassUnicode, ClassUnicodeRange, Hir, HirKind,
    Look,
};
use thiserror::Error;

use crate::domain::FriggError;

use super::file_pieces::Needed;
use super::{
    MAX_REGEX_ALTERNATIONS, MAX_REGEX_DFA_SIZE_LIMIT_BYTES, MAX_REGEX_GROUPS,
    MAX_REGEX_PATTERN_BYTES, MAX_REGEX_QUANTIFIERS, MAX_REGEX_SIZE_LIMIT_BYTES,
};

/// A line-scoped matcher and its optional prefilters.
#[derive(Debug, Clone)]
pub(super) enum LinePattern {
    Literal {
        text: Box<memmem::Finder<'static>>,
        needed: Option<Needed>,
    },
    Regex {
        regex: Regex,
        /// Finds a part of every match in the bytes of a file.
        required: Option<bytes::Regex>,
        needed: Option<Needed>,
    },
}

impl LinePattern {
    pub(super) fn literal(query: &str) -> Self {
        Self::Literal {
            text: Box::new(memmem::Finder::new(query).into_owned()),
            needed: Needed::by_text(query),
        }
    }

    pub(super) fn regex(pattern: &str) -> Result<Self, RegexSearchError> {
        validate_regex_budget(pattern)?;
        let Ok(hir) = regex_syntax::parse(pattern) else {
            // Compile the original pattern to report the error at its source position.
            let regex = compile(pattern)?;
            return Ok(Self::Regex {
                regex,
                required: None,
                needed: None,
            });
        };
        let within_line = within_line(&hir);
        Ok(Self::Regex {
            regex: compile(&within_line.to_string())?,
            required: required_part(&within_line)
                .filter(|part| part.properties().minimum_len() > Some(0))
                .and_then(|part| bytes::Regex::new(&part.to_string()).ok()),
            needed: Needed::by_regex(&hir),
        })
    }

    /// Required trigrams, or `None` when the pattern cannot safely exclude files.
    pub(super) fn needed(&self) -> Option<&Needed> {
        match self {
            Self::Literal { needed, .. } | Self::Regex { needed, .. } => needed.as_ref(),
        }
    }

    /// Byte prefiltering is safe only when lossy decoding cannot introduce the required text.
    pub(super) fn has_required(&self) -> bool {
        match self {
            Self::Literal { text, .. } => {
                memmem::find(text.needle(), "\u{fffd}".as_bytes()).is_none()
            }
            Self::Regex { required, .. } => required.is_some(),
        }
    }

    /// The first place in the bytes of a file whose line can have a match.
    pub(super) fn find_required(&self, content: &[u8]) -> Option<usize> {
        match self {
            Self::Literal { text, .. } => text.find(content),
            Self::Regex { required, .. } => {
                let found = required.as_ref()?.find(content);
                found.map(|found| found.start())
            }
        }
    }

    /// Normalize CRLF so `$` matches immediately before either line ending.
    pub(super) fn prepare<'a>(&self, text: Cow<'a, str>) -> Cow<'a, str> {
        if matches!(self, Self::Regex { .. }) && text.contains("\r\n") {
            return Cow::Owned(text.replace("\r\n", "\n"));
        }
        text
    }

    /// Calls `visit` with the byte offset and length of each match in order.
    ///
    /// `text` comes from [`Self::prepare`] and has no line end after its last line.
    pub(super) fn for_each_match(&self, text: &str, mut visit: impl FnMut(usize, usize)) {
        match self {
            // No line contains a line end.
            Self::Literal { text: wanted, .. } if wanted.needle().contains(&b'\n') => {}
            Self::Literal { text: wanted, .. } => {
                let len = wanted.needle().len();
                wanted
                    .find_iter(text.as_bytes())
                    .for_each(|start| visit(start, len));
            }
            Self::Regex { regex, .. } => {
                regex
                    .find_iter(text)
                    .for_each(|found| visit(found.start(), found.len()));
            }
        }
    }
}

/// Rewrites a pattern so that it finds in a whole file what the original finds in each line.
fn within_line(hir: &Hir) -> Hir {
    match hir.kind() {
        HirKind::Literal(text) if text.0.contains(&b'\n') => Hir::fail(),
        HirKind::Class(Class::Unicode(class)) => {
            let mut class = class.clone();
            class.difference(&ClassUnicode::new([ClassUnicodeRange::new('\n', '\n')]));
            Hir::class(Class::Unicode(class))
        }
        HirKind::Class(Class::Bytes(class)) => {
            let mut class = class.clone();
            class.difference(&ClassBytes::new([ClassBytesRange::new(b'\n', b'\n')]));
            Hir::class(Class::Bytes(class))
        }
        HirKind::Look(Look::Start) => Hir::look(Look::StartLF),
        HirKind::Look(Look::End) => Hir::look(Look::EndLF),
        HirKind::Repetition(repetition) => {
            Hir::repetition(repetition.with(within_line(&repetition.sub)))
        }
        HirKind::Capture(capture) => Hir::capture(Capture {
            index: capture.index,
            name: capture.name.clone(),
            sub: Box::new(within_line(&capture.sub)),
        }),
        HirKind::Concat(parts) => Hir::concat(parts.iter().map(within_line).collect()),
        HirKind::Alternation(parts) => Hir::alternation(parts.iter().map(within_line).collect()),
        HirKind::Empty | HirKind::Literal(_) | HirKind::Look(_) => hir.clone(),
    }
}

/// Extract a mandatory literal run or alternation for fast byte-level rejection.
fn required_part(hir: &Hir) -> Option<Hir> {
    match hir.kind() {
        HirKind::Capture(capture) => required_part(&capture.sub),
        HirKind::Repetition(repetition) if repetition.min > 0 => required_part(&repetition.sub),
        HirKind::Alternation(branches) => {
            let branches = branches.iter().map(required_part);
            branches.collect::<Option<_>>().map(Hir::alternation)
        }
        HirKind::Concat(parts) => {
            let mut found = Vec::new();
            for parts in parts.chunk_by(|left, right| is_text(left) && is_text(right)) {
                found.extend(match parts {
                    [part] => required_part(part),
                    // Zero-width assertions do not interrupt a literal run.
                    parts => Some(Hir::concat(
                        parts
                            .iter()
                            .filter(|part| !is_look(part))
                            .cloned()
                            .collect(),
                    )),
                });
            }
            found
                .into_iter()
                .max_by_key(|part| part.properties().minimum_len())
        }
        _ => (is_text(hir) && !is_look(hir)).then(|| hir.clone()),
    }
}

/// A literal, small Unicode class, or zero-width assertion that can join a required run.
fn is_text(hir: &Hir) -> bool {
    match hir.kind() {
        HirKind::Literal(text) => {
            std::str::from_utf8(&text.0).is_ok_and(|text| !text.contains('\u{fffd}'))
        }
        HirKind::Class(Class::Unicode(class)) => {
            // Unicode case folding can add alternatives such as the Kelvin sign for `k`.
            let chars = class.iter().flat_map(|range| range.start()..=range.end());
            let chars = chars.take(5).collect::<Vec<_>>();
            (1..5).contains(&chars.len()) && !chars.contains(&'\u{fffd}')
        }
        HirKind::Look(_) => true,
        _ => false,
    }
}

fn is_look(hir: &Hir) -> bool {
    matches!(hir.kind(), HirKind::Look(_))
}

/// Validation or compilation failure for a user-supplied regex search pattern.
#[derive(Debug, Error)]
pub enum RegexSearchError {
    #[error("regex pattern must not be empty")]
    EmptyPattern,
    #[error("regex pattern length {actual} exceeds limit {max}")]
    PatternTooLong { actual: usize, max: usize },
    #[error("regex pattern alternation count {actual} exceeds limit {max}")]
    TooManyAlternations { actual: usize, max: usize },
    #[error("regex pattern group count {actual} exceeds limit {max}")]
    TooManyGroups { actual: usize, max: usize },
    #[error("regex pattern quantifier count {actual} exceeds limit {max}")]
    TooManyQuantifiers { actual: usize, max: usize },
    #[error("invalid regex: {0}")]
    InvalidRegex(#[from] regex::Error),
}

impl RegexSearchError {
    /// Stable machine-readable error code for MCP and CLI surfaces.
    pub fn code(&self) -> &'static str {
        match self {
            Self::EmptyPattern => "regex_empty_pattern",
            Self::PatternTooLong { .. } => "regex_pattern_too_long",
            Self::TooManyAlternations { .. } => "regex_too_many_alternations",
            Self::TooManyGroups { .. } => "regex_too_many_groups",
            Self::TooManyQuantifiers { .. } => "regex_too_many_quantifiers",
            Self::InvalidRegex(_) => "regex_invalid_pattern",
        }
    }
}

/// Compile the original pattern under Frigg's syntax and memory budgets. Unlike the
/// native file scanner, this does not rewrite the expression for line-local matching.
pub fn compile_safe_regex(pattern: &str) -> Result<Regex, RegexSearchError> {
    validate_regex_budget(pattern)?;
    compile(pattern)
}

fn compile(pattern: &str) -> Result<Regex, RegexSearchError> {
    RegexBuilder::new(pattern)
        .size_limit(MAX_REGEX_SIZE_LIMIT_BYTES)
        .dfa_size_limit(MAX_REGEX_DFA_SIZE_LIMIT_BYTES)
        .build()
        .map_err(RegexSearchError::InvalidRegex)
}

pub(super) fn regex_error_to_frigg_error(err: RegexSearchError) -> FriggError {
    FriggError::InvalidInput(format!("regex search error [{}]: {err}", err.code()))
}

fn validate_regex_budget(pattern: &str) -> Result<(), RegexSearchError> {
    if pattern.is_empty() {
        return Err(RegexSearchError::EmptyPattern);
    }

    if pattern.len() > MAX_REGEX_PATTERN_BYTES {
        return Err(RegexSearchError::PatternTooLong {
            actual: pattern.len(),
            max: MAX_REGEX_PATTERN_BYTES,
        });
    }

    let alternations = count_unescaped_regex_chars(pattern, &['|']);
    if alternations > MAX_REGEX_ALTERNATIONS {
        return Err(RegexSearchError::TooManyAlternations {
            actual: alternations,
            max: MAX_REGEX_ALTERNATIONS,
        });
    }

    let groups = count_unescaped_regex_chars(pattern, &['(']);
    if groups > MAX_REGEX_GROUPS {
        return Err(RegexSearchError::TooManyGroups {
            actual: groups,
            max: MAX_REGEX_GROUPS,
        });
    }

    let quantifiers = count_unescaped_regex_chars(pattern, &['*', '+', '?', '{']);
    if quantifiers > MAX_REGEX_QUANTIFIERS {
        return Err(RegexSearchError::TooManyQuantifiers {
            actual: quantifiers,
            max: MAX_REGEX_QUANTIFIERS,
        });
    }

    Ok(())
}

fn count_unescaped_regex_chars(pattern: &str, targets: &[char]) -> usize {
    let mut count = 0usize;
    let mut escaped = false;
    let mut in_class = false;

    for ch in pattern.chars() {
        if escaped {
            escaped = false;
            continue;
        }

        if ch == '\\' {
            escaped = true;
            continue;
        }

        if ch == '[' {
            in_class = true;
            continue;
        }

        if ch == ']' && in_class {
            in_class = false;
            continue;
        }

        if in_class {
            continue;
        }

        if targets.contains(&ch) {
            count += 1;
        }
    }

    count
}
