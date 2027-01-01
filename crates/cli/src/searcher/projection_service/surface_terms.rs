//! Block-local inverted index for surface-term overlap and exact matches. Live rows override
//! snapshot terms for changed files.

use std::collections::BTreeMap;
use std::sync::Arc;

use rustc_hash::FxHashMap;
use serde::Deserialize;

use crate::storage::{PathSurfaceTermProjection, ProjectionRows, Text};

use super::super::lexical_channel::HybridPathWitnessQueryContext;
use super::changed_files::ChangedFiles;
use super::texts::Texts;

/// Sorted paths and terms support binary search within one projection block.
#[derive(Debug, Default)]
pub(crate) struct TermBlock {
    paths: Texts,
    terms: Texts,
    /// Exclusive end of each term's posting list in `files`.
    term_ends: Box<[u32]>,
    files: Box<[FileWithTerm]>,
}

#[derive(Debug, Clone, Copy)]
struct FileWithTerm {
    path: u32,
    weight: u16,
    is_exact: bool,
}

/// A [`PathSurfaceTermProjection`] that borrows its texts.
#[derive(Deserialize)]
pub(super) struct TermRow<'a>(
    #[serde(borrow)] Text<'a>,
    #[serde(borrow)] BTreeMap<Text<'a>, u16>,
    #[serde(borrow)] Vec<Text<'a>>,
);

impl<'a> From<&'a PathSurfaceTermProjection> for TermRow<'a> {
    fn from(row: &'a PathSurfaceTermProjection) -> Self {
        let weights = row.term_weights.iter();
        Self(
            Text::from(&row.path),
            weights
                .map(|(term, weight)| (term.into(), *weight))
                .collect(),
            row.exact_terms.iter().map(Text::from).collect(),
        )
    }
}

/// Surface-term evidence for one file and query.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct TermMatch {
    /// Capped sum of matching term weights.
    pub(crate) weight: u32,
    pub(crate) is_exact: bool,
}

impl TermMatch {
    fn of_row(
        row: &PathSurfaceTermProjection,
        query_context: &HybridPathWitnessQueryContext,
    ) -> Self {
        let terms = query_context.query_overlap_terms.iter();
        let weights = terms.filter_map(|term| row.term_weights.get(term));
        let mut exact_terms = query_context.exact_terms.iter();
        Self {
            weight: weights.copied().map(u32::from).sum::<u32>().min(20),
            is_exact: exact_terms.any(|term| row.exact_terms.contains(term)),
        }
    }
}

impl TermBlock {
    /// In the order of their paths.
    fn files_with(&self, term: &str) -> &[FileWithTerm] {
        let Some(term) = self.terms.find(term) else {
            return &[];
        };
        let term = term as usize;
        let start = term.checked_sub(1).map_or(0, |last| self.term_ends[last]);
        &self.files[start as usize..self.term_ends[term] as usize]
    }

    fn matches(
        &self,
        query_context: &HybridPathWitnessQueryContext,
    ) -> impl Iterator<Item = (&str, TermMatch)> {
        let mut matches = vec![TermMatch::default(); self.paths.len()];
        for term in &query_context.query_overlap_terms {
            for file in self.files_with(term) {
                let found = &mut matches[file.path as usize];
                found.weight = (found.weight + u32::from(file.weight)).min(20);
            }
        }
        for term in &query_context.exact_terms {
            for file in self.files_with(term).iter().filter(|file| file.is_exact) {
                matches[file.path as usize].is_exact = true;
            }
        }
        self.paths.iter().zip(matches)
    }
}

impl From<&[PathSurfaceTermProjection]> for TermBlock {
    fn from(rows: &[PathSurfaceTermProjection]) -> Self {
        rows.iter().map(TermRow::from).collect::<Vec<_>>().into()
    }
}

impl From<Vec<TermRow<'_>>> for TermBlock {
    fn from(mut rows: Vec<TermRow<'_>>) -> Self {
        rows.sort_by(|TermRow(left, ..), TermRow(right, ..)| left.cmp(right));
        let paths = rows.iter().map(|TermRow(path, ..)| &path.0).collect();
        let mut entries = Vec::new();
        for (TermRow(_, mut term_weights, exact_terms), path) in rows.into_iter().zip(0..) {
            for term in &exact_terms {
                term_weights.entry(term.clone()).or_insert(0);
            }
            entries.extend(term_weights.into_iter().map(|(term, weight)| {
                let is_exact = exact_terms.contains(&term);
                let file = FileWithTerm {
                    path,
                    weight,
                    is_exact,
                };
                (term, file)
            }));
        }
        entries.sort_unstable_by(|(left, file), (right, other)| {
            (left, file.path).cmp(&(right, other.path))
        });
        let files_by_term = entries.chunk_by(|(left, _), (right, _)| left == right);
        let mut end = 0;
        let term_ends = files_by_term.clone().map(|files| {
            end += files.len() as u32;
            end
        });
        Self {
            paths,
            term_ends: term_ends.collect(),
            terms: files_by_term.map(|files| &files[0].0.0).collect(),
            files: entries.iter().map(|(_, file)| *file).collect(),
        }
    }
}

#[derive(Clone)]
pub(in crate::searcher) struct SurfaceTerms {
    changed: Arc<ChangedFiles>,
    stored: Arc<ProjectionRows<TermBlock>>,
}

impl SurfaceTerms {
    pub(in crate::searcher) fn new(
        changed: Arc<ChangedFiles>,
        stored: Arc<ProjectionRows<TermBlock>>,
    ) -> Self {
        Self { changed, stored }
    }

    /// Prefilter changed files before parsing so narrow queries need not parse a whole branch.
    pub(in crate::searcher) fn for_question(
        &self,
        query_context: &HybridPathWitnessQueryContext,
    ) -> QuestionTerms<'_> {
        let words = query_context.query_overlap_terms.iter();
        let words = words.chain(&query_context.exact_terms).map(String::as_str);
        let without_match = self.changed.read_matching(&words.collect::<Vec<_>>());
        let stored = self.stored.iter();
        let stored = stored.flat_map(|block| block.matches(query_context));
        let changed = self.changed.paths().map(|path| {
            let found = if without_match.contains(path) {
                TermMatch::default()
            } else {
                let rows = self.changed.rows_of(path);
                rows.map_or_else(TermMatch::default, |rows| {
                    TermMatch::of_row(&rows.surface_terms, query_context)
                })
            };
            (path, found)
        });
        let count = self.stored.iter().map(|block| block.paths.len()).sum();
        let mut matches = FxHashMap::with_capacity_and_hasher(count, Default::default());
        matches.extend(stored.chain(changed));
        QuestionTerms { matches }
    }

    /// Match exact terms in caller order. Skip paths without a row; return `None`
    /// for a row without a match so the graph channel can still try its file stem.
    pub(in crate::searcher) fn first_exact_terms<'p, 't>(
        &self,
        paths: impl Iterator<Item = &'p str>,
        terms: &'t [String],
    ) -> impl Iterator<Item = (&'p str, Option<&'t String>)> {
        let blocks = self.stored.iter().collect::<Vec<_>>();
        paths.filter_map(move |path| {
            if let Some(rows) = self.changed.rows_of(path) {
                let exact = &rows.surface_terms.exact_terms;
                return Some((path, terms.iter().find(|term| exact.contains(term))));
            }
            let is_before = |block: &&TermBlock| block.paths.last().is_some_and(|last| last < path);
            let block = blocks.get(blocks.partition_point(is_before))?;
            let own = block.paths.find(path)?;
            let is_exact = |term: &&String| {
                let files = block.files_with(term);
                let own = files.binary_search_by_key(&own, |file| file.path);
                own.is_ok_and(|own| files[own].is_exact)
            };
            Some((path, terms.iter().find(is_exact)))
        })
    }
}

/// Per-path matches for a single query.
pub(in crate::searcher) struct QuestionTerms<'a> {
    matches: FxHashMap<&'a str, TermMatch>,
}

impl QuestionTerms<'_> {
    /// Returns `None` for a file without a row.
    pub(in crate::searcher) fn get(&self, path: &str) -> Option<TermMatch> {
        self.matches.get(path).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_terms_match_like_the_rows_they_come_from() {
        let row = |path: &str, weights: &[(&str, u16)], exact: &[&str]| PathSurfaceTermProjection {
            path: path.to_owned(),
            term_weights: weights
                .iter()
                .map(|(term, weight)| ((*term).to_owned(), *weight))
                .collect(),
            exact_terms: exact.iter().map(|term| (*term).to_owned()).collect(),
        };
        let rows = [
            row("src/a.rs", &[("loader", 3)], &["parser"]),
            row("src/b.rs", &[("config", 15), ("loader", 15)], &["loader"]),
            row(
                "src/config.rs",
                &[("config", 7), ("loader", 9)],
                &["config"],
            ),
            row("src/empty.rs", &[], &[]),
        ];
        let query_context = HybridPathWitnessQueryContext::from_query_text("config loader parser");
        // Two blocks, as an index with more files has them.
        let blocks = rows.chunks(3).map(TermBlock::from);
        let stored = ProjectionRows::from(blocks.collect::<Vec<_>>());
        let surface_terms = SurfaceTerms::new(Arc::default(), Arc::new(stored));

        let question = surface_terms.for_question(&query_context);
        let found = rows.each_ref().map(|row| question.get(&row.path));
        let expected = [(3, true), (20, true), (16, true), (0, false)];
        let expected = expected.map(|(weight, is_exact)| Some(TermMatch { weight, is_exact }));
        assert_eq!(found, expected);
        assert_eq!(
            rows.each_ref()
                .map(|row| Some(TermMatch::of_row(row, &query_context))),
            expected
        );
        assert_eq!(question.get("src/other.rs"), None);

        let terms = ["config", "parser", "loader"].map(str::to_owned);
        let paths = ["src/a.rs", "src/b.rs", "src/empty.rs", "src/other.rs"];
        let exact = surface_terms.first_exact_terms(paths.into_iter(), &terms);
        let exact = exact.map(|(path, term)| (path, term.map(String::as_str)));
        assert_eq!(
            exact.collect::<Vec<_>>(),
            [
                ("src/a.rs", Some("parser")),
                ("src/b.rs", Some("loader")),
                ("src/empty.rs", None)
            ]
        );
    }
}
