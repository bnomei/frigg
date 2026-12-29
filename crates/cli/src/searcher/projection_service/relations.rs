//! Relations between files, as ranking reads them.
//!
//! A repository can have a hundred thousand of them, and their paths, kinds and terms repeat. Each
//! stored block keeps every text once, and its relations hold the number of the text. So a question
//! has to look at each text of a block only once.

use rustc_hash::FxHashMap;

use crate::storage::{PathRelationProjection, ProjectionRows};

/// One element per stored block.
pub(crate) type PathRelations = ProjectionRows<RelationBlock>;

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

/// Texts by the order of their first appearance.
#[derive(Default)]
struct Numbers(FxHashMap<Box<str>, u32>);

impl Numbers {
    fn of(&mut self, text: String) -> u32 {
        let next = self.0.len() as u32;
        *self.0.entry(text.into_boxed_str()).or_insert(next)
    }
}

impl From<Vec<PathRelationProjection>> for RelationBlock {
    fn from(rows: Vec<PathRelationProjection>) -> Self {
        let mut paths = Numbers::default();
        let mut names = Numbers::default();
        let mut shared_terms = Vec::new();
        let mut relations = Vec::with_capacity(rows.len());
        for row in rows {
            let first_term = shared_terms.len() as u32;
            shared_terms.extend(row.shared_terms.into_iter().map(|term| names.of(term)));
            relations.push(PathRelation {
                src: paths.of(row.src_path),
                dst: paths.of(row.dst_path),
                kind: names.of(row.relation_kind),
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
            paths: paths.into_iter().map(|(path, _)| path).collect(),
            names: names.into_iter().map(|(name, _)| name).collect(),
            shared_terms,
            relations,
        }
    }
}

/// Relations that were not stored, as a single block.
impl From<Vec<PathRelationProjection>> for PathRelations {
    fn from(rows: Vec<PathRelationProjection>) -> Self {
        vec![RelationBlock::from(rows)].into()
    }
}
