//! Rejects sources missing required query literals before parsing. Only mandatory captures
//! are safe to filter: a text predicate can succeed when its capture is absent.

use memchr::memmem::Finder;
use regex_syntax::ParserBuilder;
use regex_syntax::hir::{Hir, HirKind};

use super::pattern::{DONE, NONE, Patterns};
use super::{Condition, Predicate};

/// Alternative literals that can satisfy one text requirement.
type AnyOf = Box<[Finder<'static>]>;

/// A file passes the prefilter if any pattern has at least one literal from
/// every group. A pattern with no requirements therefore passes every file.
#[derive(Debug)]
pub(super) struct NeededTexts(Box<[Box<[AnyOf]>]>);

impl NeededTexts {
    pub(super) fn new(patterns: &Patterns, predicates: &[Box<[Predicate]>]) -> Self {
        let needs = predicates.iter().enumerate().map(|(pattern, predicates)| {
            let positive = predicates.iter().filter(|p| p.is_positive && p.for_all);
            positive
                .filter(|predicate| is_always_captured(patterns, pattern, predicate.capture))
                .flat_map(|predicate| needs_of(&predicate.condition))
                .map(|texts| texts.iter().map(|text| finder(text)).collect())
                .collect()
        });
        Self(needs.collect())
    }

    pub(super) fn are_in(&self, source: &[u8]) -> bool {
        self.0.iter().any(|needs| {
            needs
                .iter()
                .all(|texts| texts.iter().any(|text| text.find(source).is_some()))
        })
    }
}

fn finder(text: &[u8]) -> Finder<'static> {
    Finder::new(text).into_owned()
}

/// Every path must reach this capture before it ends or becomes certain to match.
/// [`super::Query::captures`] can emit earlier captures at either point.
fn is_always_captured(patterns: &Patterns, pattern: usize, capture: u16) -> bool {
    let starts = patterns.starts.iter();
    let mut pending: Vec<usize> = starts
        .filter(|start| usize::from(start.pattern) == pattern)
        .map(|start| usize::from(start.step))
        .collect();
    let mut is_seen = vec![false; patterns.steps.len()];
    while let Some(index) = pending.pop() {
        if std::mem::replace(&mut is_seen[index], true) {
            continue;
        }
        let step = &patterns.steps[index];
        if step.alternative != NONE {
            pending.push(usize::from(step.alternative));
        }
        if step.is_dead_end {
            continue;
        }
        if step.depth == DONE || step.root_pattern_guaranteed {
            return false;
        }
        if step.is_pass_through || step.capture_ids().all(|id| id != capture) {
            pending.push(index + 1);
        }
    }
    true
}

/// Extracts only necessary literals; capture-to-capture equality imposes none.
fn needs_of(condition: &Condition) -> Vec<Vec<Box<[u8]>>> {
    match condition {
        Condition::SameAs(_) => Vec::new(),
        Condition::Is(text) => vec![vec![text.as_bytes().into()]],
        Condition::IsOneOf(texts) => {
            vec![texts.iter().map(|text| text.as_bytes().into()).collect()]
        }
        Condition::Matches(regex) => {
            let mut needs = Vec::new();
            // The parser of `regex::bytes`, which already accepted the expression.
            let parsed = ParserBuilder::new()
                .utf8(false)
                .build()
                .parse(regex.as_str());
            if let Ok(hir) = parsed {
                add_needs_of_regex(&hir, &mut needs);
            }
            needs
        }
    }
}

fn add_needs_of_regex(hir: &Hir, needs: &mut Vec<Vec<Box<[u8]>>>) {
    match hir.kind() {
        HirKind::Literal(text) => needs.push(vec![text.0.clone()]),
        HirKind::Capture(capture) => add_needs_of_regex(&capture.sub, needs),
        HirKind::Repetition(repetition) if repetition.min > 0 => {
            add_needs_of_regex(&repetition.sub, needs);
        }
        HirKind::Concat(parts) => parts
            .iter()
            .for_each(|part| add_needs_of_regex(part, needs)),
        HirKind::Alternation(branches) => {
            // Prefer the group with the longest minimum literal in each branch.
            let best = branches.iter().map(|branch| {
                let mut needs = Vec::new();
                add_needs_of_regex(branch, &mut needs);
                let shortest = |texts: &Vec<Box<[u8]>>| texts.iter().map(|text| text.len()).min();
                needs.into_iter().max_by_key(shortest)
            });
            if let Some(best) = best.collect::<Option<Vec<_>>>() {
                needs.push(best.concat());
            }
        }
        _ => {}
    }
}
