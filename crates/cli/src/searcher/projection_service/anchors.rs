//! Ranked anchor sketches by path, with lazy live replacements for changed files.

use std::ops::Range;
use std::sync::Arc;

use crate::storage::{PathAnchorSketchProjection, ProjectionRows};

use super::changed_files::ChangedFiles;
use super::texts::Texts;

/// A stored block groups contiguous anchors by sorted path.
#[derive(Debug)]
pub(crate) struct AnchorBlock {
    paths: Texts,
    /// Exclusive end of each file's range in `anchors`.
    file_ends: Box<[u32]>,
    anchors: Box<[KeptAnchor]>,
    /// Indexed in parallel with `anchors`.
    excerpts: Texts,
    /// Concatenated term ranges in anchor order.
    terms: Texts,
}

#[derive(Debug)]
struct KeptAnchor {
    rank: usize,
    line: usize,
    score_hint: usize,
    terms: Range<u32>,
}

/// Borrowed line, excerpt, and terms for scoring a path-witness anchor.
#[derive(Debug, Clone, Copy)]
pub(in crate::searcher) struct Anchor<'a> {
    block: &'a AnchorBlock,
    number: u32,
}

impl<'a> Anchor<'a> {
    fn kept(self) -> &'a KeptAnchor {
        &self.block.anchors[self.number as usize]
    }

    pub(in crate::searcher) fn rank(self) -> usize {
        self.kept().rank
    }

    pub(in crate::searcher) fn line(self) -> usize {
        self.kept().line
    }

    pub(in crate::searcher) fn score_hint(self) -> usize {
        self.kept().score_hint
    }

    pub(in crate::searcher) fn excerpt(self) -> &'a str {
        self.block.excerpts.get(self.number)
    }

    pub(in crate::searcher) fn terms(self) -> impl Iterator<Item = &'a str> {
        let terms = self.kept().terms.clone();
        terms.map(|term| self.block.terms.get(term))
    }
}

impl AnchorBlock {
    /// Anchors of a file, best rank first.
    fn of_file(&self, path: &str) -> Option<impl Iterator<Item = Anchor<'_>>> {
        let file = self.paths.find(path)? as usize;
        let start = file.checked_sub(1).map_or(0, |last| self.file_ends[last]);
        let numbers = start..self.file_ends[file];
        Some(numbers.map(|number| Anchor {
            block: self,
            number,
        }))
    }
}

/// Takes rows that are sorted by path and rank.
impl From<Vec<PathAnchorSketchProjection>> for AnchorBlock {
    fn from(rows: Vec<PathAnchorSketchProjection>) -> Self {
        let files = rows.chunk_by(|left, right| left.path == right.path);
        let mut end = 0;
        let file_ends = files.clone().map(|anchors| {
            end += anchors.len() as u32;
            end
        });
        let file_ends = file_ends.collect();
        let mut end = 0;
        let anchors = rows.iter().map(|row| {
            let start = end;
            end += row.terms.len() as u32;
            KeptAnchor {
                rank: row.anchor_rank,
                line: row.line,
                score_hint: row.score_hint,
                terms: start..end,
            }
        });
        Self {
            anchors: anchors.collect(),
            file_ends,
            paths: files.map(|anchors| &anchors[0].path).collect(),
            excerpts: rows.iter().map(|row| &row.excerpt).collect(),
            terms: rows.iter().flat_map(|row| &row.terms).collect(),
        }
    }
}

#[derive(Clone)]
pub(in crate::searcher) struct AnchorsByPath {
    changed: Arc<ChangedFiles>,
    stored: Arc<ProjectionRows<AnchorBlock>>,
}

impl AnchorsByPath {
    pub(super) fn new(
        changed: Arc<ChangedFiles>,
        stored: Arc<ProjectionRows<AnchorBlock>>,
    ) -> Self {
        Self { changed, stored }
    }

    /// Read a changed file on first use. An empty live anchor set still replaces
    /// the stored sketches rather than falling back to the snapshot.
    pub(in crate::searcher) fn get(&self, path: &str) -> Option<impl Iterator<Item = Anchor<'_>>> {
        let block = match self.changed.rows_of(path) {
            Some(rows) => &rows.anchors,
            // The blocks follow the order of the paths.
            None => self
                .stored
                .first_not(|block| block.paths.last().is_some_and(|last| last < path))?,
        };
        block.of_file(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_anchors_are_those_of_the_rows_they_come_from() {
        let row =
            |path: &str, rank: usize, excerpt: &str, terms: &[&str]| PathAnchorSketchProjection {
                path: path.to_owned(),
                anchor_rank: rank,
                line: 10 * rank + excerpt.len(),
                anchor_kind: "symbol".to_owned(),
                excerpt: excerpt.to_owned(),
                terms: terms.iter().map(|term| (*term).to_owned()).collect(),
                score_hint: 7 * rank + terms.len(),
            };
        let files = [
            vec![
                row("src/a.rs", 0, "fn größe()", &["größe"]),
                row("src/a.rs", 1, "", &[]),
                row("src/a.rs", 2, "struct Loader", &["struct", "loader"]),
            ],
            vec![row("src/b.rs", 0, "mod parser", &["parser", "mod", "b"])],
            vec![
                row("src/d.rs", 0, "enum Kind", &["kind"]),
                row("src/d.rs", 1, "trait Shape", &["trait", "shape"]),
            ],
        ];
        // Two blocks, as an index with more files has them.
        let blocks = files
            .chunks(2)
            .map(|files| AnchorBlock::from(files.concat()));
        let stored = ProjectionRows::from(blocks.collect::<Vec<_>>());
        let anchors = AnchorsByPath::new(Arc::default(), Arc::new(stored));

        for rows in &files {
            let path = &rows[0].path;
            let found = anchors.get(path).expect("file has anchors");
            let found = found.map(|anchor| PathAnchorSketchProjection {
                path: path.clone(),
                anchor_rank: anchor.rank(),
                line: anchor.line(),
                anchor_kind: "symbol".to_owned(),
                excerpt: anchor.excerpt().to_owned(),
                terms: anchor.terms().map(str::to_owned).collect(),
                score_hint: anchor.score_hint(),
            });
            assert_eq!(found.collect::<Vec<_>>(), *rows);
        }
        for path in ["src/0.rs", "src/aa.rs", "src/c.rs", "src/e.rs"] {
            assert!(anchors.get(path).is_none(), "{path}");
        }
    }
}
