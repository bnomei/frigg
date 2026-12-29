//! Patterns for text search: budgets for regexes from outside, and matching within lines.
//!
//! A match never crosses a line. Files are still searched as a whole, because looking at every
//! line on its own costs far more than the search.

use std::borrow::Cow;

use memchr::memmem;
use regex::{Regex, RegexBuilder};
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

/// What a text search looks for in each line of a file.
#[derive(Debug, Clone)]
pub(super) enum LinePattern {
    Literal {
        text: memmem::Finder<'static>,
        needed: Option<Needed>,
    },
    Regex {
        regex: Regex,
        /// A text that is part of every match.
        required: Option<memmem::Finder<'static>>,
        needed: Option<Needed>,
    },
}

impl LinePattern {
    pub(super) fn literal(query: &str) -> Self {
        Self::Literal {
            text: memmem::Finder::new(query).into_owned(),
            needed: Needed::by_text(query),
        }
    }

    pub(super) fn regex(pattern: &str) -> Result<Self, RegexSearchError> {
        validate_regex_budget(pattern)?;
        let Ok(hir) = regex_syntax::parse(pattern) else {
            // Fails as well, with an error that shows the place in the pattern.
            let regex = compile(pattern)?;
            return Ok(Self::Regex {
                regex,
                required: None,
                needed: None,
            });
        };
        Ok(Self::Regex {
            regex: compile(&within_line(&hir).to_string())?,
            required: longest_literal(&hir).map(|text| memmem::Finder::new(text).into_owned()),
            needed: Needed::by_regex(&hir),
        })
    }

    /// What the file of a match has. `None` if any file can have a match.
    pub(super) fn needed(&self) -> Option<&Needed> {
        match self {
            Self::Literal { needed, .. } | Self::Regex { needed, .. } => needed.as_ref(),
        }
    }

    /// Whether the bytes of a file already show that its text has no match.
    ///
    /// Decoding only adds the replacement character, so any other text is in the bytes as well.
    pub(super) fn is_missing_in(&self, content: &[u8]) -> bool {
        let required = match self {
            Self::Literal { text, .. } => Some(text),
            Self::Regex { required, .. } => required.as_ref(),
        };
        required.is_some_and(|required| {
            memmem::find(required.needle(), "\u{fffd}".as_bytes()).is_none()
                && required.find(content).is_none()
        })
    }

    /// `$` has to match in front of either kind of line end.
    pub(super) fn prepare<'a>(&self, text: Cow<'a, str>) -> Cow<'a, str> {
        if matches!(self, Self::Regex { .. }) && text.contains("\r\n") {
            return Cow::Owned(text.replace("\r\n", "\n"));
        }
        text
    }

    /// Calls `visit` with the start of every match in `text`, in order.
    ///
    /// `text` comes from [`Self::prepare`] and has no line end after its last line.
    pub(super) fn for_each_start(&self, text: &str, mut visit: impl FnMut(usize)) {
        match self {
            // No line contains a line end.
            Self::Literal { text: wanted, .. } if wanted.needle().contains(&b'\n') => {}
            Self::Literal { text: wanted, .. } => {
                wanted.find_iter(text.as_bytes()).for_each(visit);
            }
            Self::Regex {
                regex, required, ..
            } => {
                if required
                    .as_ref()
                    .is_some_and(|required| required.find(text.as_bytes()).is_none())
                {
                    return;
                }
                regex.find_iter(text).for_each(|found| visit(found.start()));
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

/// The longest text that every match contains.
fn longest_literal(hir: &Hir) -> Option<&[u8]> {
    match hir.kind() {
        HirKind::Literal(text) => Some(&text.0),
        HirKind::Capture(capture) => longest_literal(&capture.sub),
        HirKind::Repetition(repetition) if repetition.min > 0 => longest_literal(&repetition.sub),
        HirKind::Concat(parts) => parts
            .iter()
            .filter_map(longest_literal)
            .max_by_key(|text| text.len()),
        _ => None,
    }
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

/// Compiles a regex after enforcing Frigg's pattern-size and structural budgets.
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
