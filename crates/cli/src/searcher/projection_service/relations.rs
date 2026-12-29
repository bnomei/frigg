//! Relations between files, as ranking reads them.
//!
//! A repository can have a hundred thousand of them, and their paths, kinds and terms repeat. Each
//! stored block keeps every text once, and its relations hold the number of the text. So a question
//! has to look at each text of a block only once.

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::sync::Arc;

use rustc_hash::FxHashMap;
use serde::Deserialize;

use crate::storage::{PathRelationProjection, ProjectionRows, Text};

/// One element per stored block.
pub(crate) type PathRelations = ProjectionRows<Arc<RelationBlock>>;

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct RelationBlock {
    /// Sorted.
    paths: Vec<Box<str>>,
    /// Kinds, evidence sources and terms.
    names: Vec<Box<str>>,
    /// Terms of all relations, one relation after the other.
    shared_terms: Vec<u32>,
    relations: Vec<PathRelation>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PathRelation {
    pub(crate) src: u32,
    pub(crate) dst: u32,
    pub(crate) kind: u32,
    pub(crate) evidence_source: u32,
    pub(crate) src_family_bits: u64,
    pub(crate) dst_family_bits: u64,
    pub(crate) score_hint: usize,
    first_term: u32,
    term_count: u32,
}

/// A relation as seen from the file at one of its ends.
#[derive(Debug, Clone, Copy)]
pub(crate) struct AdjacentRelation<'a> {
    /// The file at the other end.
    pub(crate) target_path: &'a str,
    /// Whether that file is the source of the relation.
    pub(crate) target_is_source: bool,
    pub(crate) kind: &'a str,
    pub(crate) evidence_source: &'a str,
    score_hint: usize,
}

impl RelationBlock {
    pub(crate) fn iter(&self) -> std::slice::Iter<'_, PathRelation> {
        self.relations.iter()
    }

    pub(crate) fn relation(&self, index: u32) -> &PathRelation {
        &self.relations[index as usize]
    }

    /// In the order of their numbers.
    pub(crate) fn paths(&self) -> impl Iterator<Item = &str> {
        self.paths.iter().map(|path| &**path)
    }

    pub(crate) fn path(&self, number: u32) -> &str {
        &self.paths[number as usize]
    }

    pub(crate) fn path_count(&self) -> usize {
        self.paths.len()
    }

    pub(crate) fn name(&self, number: u32) -> &str {
        &self.names[number as usize]
    }

    /// In the order of their numbers.
    pub(crate) fn names(&self) -> impl Iterator<Item = &str> {
        self.names.iter().map(|name| &**name)
    }

    pub(crate) fn name_count(&self) -> usize {
        self.names.len()
    }

    pub(crate) fn shared_terms(&self, relation: &PathRelation) -> &[u32] {
        let first = relation.first_term as usize;
        &self.shared_terms[first..first + relation.term_count as usize]
    }

    /// The sources of all relations with an end for which `is_wanted` holds.
    pub(super) fn sources_with_an_end(
        &self,
        is_wanted: impl Fn(&str) -> bool,
    ) -> impl Iterator<Item = &str> {
        let wanted = self.paths().map(is_wanted).collect::<Vec<_>>();
        let relations = self
            .iter()
            .filter(move |relation| wanted[relation.src as usize] || wanted[relation.dst as usize]);
        relations.map(|relation| self.path(relation.src))
    }

    /// The relations from some files as they were stored.
    pub(super) fn rows_from(
        &self,
        sources: &BTreeSet<String>,
    ) -> impl Iterator<Item = PathRelationProjection> {
        self.rows_where(self.paths().map(|path| sources.contains(path)).collect())
    }

    /// `is_wanted` tells for the number of each path whether the relations from it are wanted.
    fn rows_where(&self, is_wanted: Vec<bool>) -> impl Iterator<Item = PathRelationProjection> {
        let relations = self.iter();
        let relations = relations.filter(move |relation| is_wanted[relation.src as usize]);
        relations.map(|relation| PathRelationProjection {
            src_path: self.path(relation.src).to_owned(),
            dst_path: self.path(relation.dst).to_owned(),
            relation_kind: self.name(relation.kind).to_owned(),
            evidence_source: self.name(relation.evidence_source).to_owned(),
            src_family_bits: relation.src_family_bits,
            dst_family_bits: relation.dst_family_bits,
            shared_terms: self
                .shared_terms(relation)
                .iter()
                .map(|term| self.name(*term).to_owned())
                .collect(),
            score_hint: relation.score_hint,
        })
    }

    fn adjacent_relations(&self, path: &str) -> impl Iterator<Item = AdjacentRelation<'_>> {
        let own = self.paths.binary_search_by(|known| (**known).cmp(path));
        let relations = own.map_or(&[][..], |_| &self.relations);
        relations.iter().flat_map(move |relation| {
            let ends = [(relation.src, relation.dst), (relation.dst, relation.src)];
            let ends = ends.into_iter().zip([false, true]);
            let from_own = ends.filter(move |((from, _), _)| own == Ok(*from as usize));
            from_own.map(|((_, target), target_is_source)| AdjacentRelation {
                target_path: self.path(target),
                target_is_source,
                kind: self.name(relation.kind),
                evidence_source: self.name(relation.evidence_source),
                score_hint: relation.score_hint,
            })
        })
    }
}

/// These relations with `rows` in place of those from `sources`. `rows` are in the order of stored
/// relations. A block without a relation from `sources` is shared.
pub(super) fn with_relations_from(
    stored: &PathRelations,
    sources: &BTreeSet<String>,
    rows: Vec<PathRelationProjection>,
) -> PathRelations {
    if stored.iter().next().is_none() {
        return rows.into();
    }
    let first_source = |block: &'_ Arc<RelationBlock>| {
        let first = block.relations.first()?;
        Some(block.path(first.src).to_owned())
    };
    let next_sources = stored.iter().skip(1).map(first_source);
    let mut rows = rows.into_iter().peekable();
    let blocks = stored.iter().zip(next_sources.chain([None]));
    let blocks = blocks.map(|(block, next_source)| {
        let is_replaced = block.paths().map(|path| sources.contains(path));
        let is_replaced = is_replaced.collect::<Vec<_>>();
        let is_before_next = |row: &PathRelationProjection| {
            next_source.as_ref().is_none_or(|next| row.src_path < *next)
        };
        let mut new_rows = Vec::from_iter(std::iter::from_fn(|| rows.next_if(is_before_next)));
        let mut relations = block.iter();
        if new_rows.is_empty() && !relations.any(|relation| is_replaced[relation.src as usize]) {
            return Arc::clone(block);
        }
        new_rows.extend(block.rows_where(is_replaced.iter().map(|replaced| !replaced).collect()));
        // Keeps the order of the relations from one file.
        new_rows.sort_by(|left, right| left.src_path.cmp(&right.src_path));
        Arc::new(RelationBlock::from(&*new_rows))
    });
    blocks.collect::<Vec<_>>().into()
}

/// Relations of a file, strongest first.
pub(crate) fn adjacent_relations<'r>(
    relations: &'r PathRelations,
    path: &str,
) -> Vec<AdjacentRelation<'r>> {
    let adjacent = relations
        .iter()
        .flat_map(|block| block.adjacent_relations(path));
    let mut adjacent = adjacent.collect::<Vec<_>>();
    let strength = |relation: &AdjacentRelation<'r>| {
        let AdjacentRelation {
            kind,
            evidence_source,
            score_hint,
            ..
        } = *relation;
        (score_hint, kind, evidence_source)
    };
    adjacent.sort_by(|left, right| {
        strength(right)
            .cmp(&strength(left))
            .then(left.target_is_source.cmp(&right.target_is_source))
            .then(left.target_path.cmp(right.target_path))
    });
    adjacent
}

/// A [`PathRelationProjection`] that borrows its texts.
#[derive(Deserialize)]
pub(super) struct RelationRow<'a> {
    #[serde(borrow)]
    src: Text<'a>,
    #[serde(borrow)]
    dst: Text<'a>,
    #[serde(borrow)]
    kind: Text<'a>,
    #[serde(borrow)]
    evidence_source: Text<'a>,
    src_family_bits: u64,
    dst_family_bits: u64,
    #[serde(borrow)]
    shared_terms: Vec<Text<'a>>,
    score_hint: usize,
}

impl<'a> From<&'a PathRelationProjection> for RelationRow<'a> {
    fn from(row: &'a PathRelationProjection) -> Self {
        Self {
            src: Text::from(&row.src_path),
            dst: Text::from(&row.dst_path),
            kind: Text::from(&row.relation_kind),
            evidence_source: Text::from(&row.evidence_source),
            src_family_bits: row.src_family_bits,
            dst_family_bits: row.dst_family_bits,
            shared_terms: row.shared_terms.iter().map(Text::from).collect(),
            score_hint: row.score_hint,
        }
    }
}

/// Texts by the order of their first appearance.
#[derive(Default)]
struct Numbers<'a>(FxHashMap<Cow<'a, str>, u32>);

impl<'a> Numbers<'a> {
    fn of(&mut self, text: Text<'a>) -> u32 {
        let next = self.0.len() as u32;
        *self.0.entry(text.0).or_insert(next)
    }
}

impl From<&[PathRelationProjection]> for RelationBlock {
    fn from(rows: &[PathRelationProjection]) -> Self {
        rows.iter()
            .map(RelationRow::from)
            .collect::<Vec<_>>()
            .into()
    }
}

impl From<Vec<RelationRow<'_>>> for RelationBlock {
    fn from(rows: Vec<RelationRow<'_>>) -> Self {
        let mut paths = Numbers::default();
        let mut names = Numbers::default();
        let mut shared_terms = Vec::new();
        let mut relations = Vec::with_capacity(rows.len());
        for row in rows {
            let first_term = shared_terms.len() as u32;
            shared_terms.extend(row.shared_terms.into_iter().map(|term| names.of(term)));
            relations.push(PathRelation {
                src: paths.of(row.src),
                dst: paths.of(row.dst),
                kind: names.of(row.kind),
                evidence_source: names.of(row.evidence_source),
                src_family_bits: row.src_family_bits,
                dst_family_bits: row.dst_family_bits,
                score_hint: row.score_hint,
                first_term,
                term_count: shared_terms.len() as u32 - first_term,
            });
        }
        shared_terms.shrink_to_fit();

        let mut names = Vec::from_iter(names.0);
        names.sort_unstable_by_key(|(_, number)| *number);
        let mut paths = Vec::from_iter(paths.0);
        paths.sort_unstable();
        let mut sorted = vec![0; paths.len()];
        for ((_, number), place) in paths.iter().zip(0..) {
            sorted[*number as usize] = place;
        }
        for relation in &mut relations {
            relation.src = sorted[relation.src as usize];
            relation.dst = sorted[relation.dst as usize];
        }
        Self {
            paths: paths.iter().map(|(path, _)| Box::from(&**path)).collect(),
            names: names.iter().map(|(name, _)| Box::from(&**name)).collect(),
            shared_terms,
            relations,
        }
    }
}

/// Relations that were not stored, as a single block.
impl From<Vec<PathRelationProjection>> for PathRelations {
    fn from(rows: Vec<PathRelationProjection>) -> Self {
        vec![Arc::new(RelationBlock::from(&*rows))].into()
    }
}
