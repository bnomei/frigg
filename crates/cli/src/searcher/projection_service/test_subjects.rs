//! Block-local test-to-subject links for ranking likely implementation and test companions.

use crate::searcher::overlay_projection::{
    StoredTestSubjectProjection, TestSubjectProjectionFlags,
};
use crate::storage::ProjectionRows;

use super::texts::{Numbers, Texts};

/// One element per stored block.
pub(crate) type TestSubjects = ProjectionRows<TestSubjectBlock>;

#[derive(Debug, Default)]
pub(crate) struct TestSubjectBlock {
    paths: Texts,
    terms: Texts,
    /// Terms of all links, one link after the other.
    shared_terms: Box<[u32]>,
    links: Box<[TestSubjectLink]>,
}

#[derive(Debug)]
pub(crate) struct TestSubjectLink {
    test: u32,
    subject: u32,
    first_term: u32,
    term_count: u32,
    pub(crate) score_hint: usize,
    pub(in crate::searcher) flags: TestSubjectProjectionFlags,
}

impl TestSubjectBlock {
    pub(crate) fn iter(&self) -> std::slice::Iter<'_, TestSubjectLink> {
        self.links.iter()
    }

    pub(crate) fn test_path(&self, link: &TestSubjectLink) -> &str {
        self.paths.get(link.test)
    }

    pub(crate) fn subject_path(&self, link: &TestSubjectLink) -> &str {
        self.paths.get(link.subject)
    }

    /// The links as they were stored.
    pub(super) fn rows(&self) -> impl Iterator<Item = StoredTestSubjectProjection> {
        self.iter().map(|link| StoredTestSubjectProjection {
            test_path: self.test_path(link).to_owned(),
            subject_path: self.subject_path(link).to_owned(),
            shared_terms: self
                .shared_terms(link)
                .iter()
                .map(|term| self.terms.get(*term).to_owned())
                .collect(),
            score_hint: link.score_hint,
            flags: link.flags.clone(),
        })
    }

    /// Unique terms in block-local ID order.
    pub(crate) fn terms(&self) -> impl Iterator<Item = &str> {
        self.terms.iter()
    }

    /// Term IDs shared by the test and its candidate subject.
    pub(crate) fn shared_terms(&self, link: &TestSubjectLink) -> &[u32] {
        let first = link.first_term as usize;
        &self.shared_terms[first..first + link.term_count as usize]
    }
}

impl From<Vec<StoredTestSubjectProjection>> for TestSubjectBlock {
    fn from(rows: Vec<StoredTestSubjectProjection>) -> Self {
        let mut paths = Numbers::default();
        let mut terms = Numbers::default();
        let mut shared_terms = Vec::new();
        let links = rows.into_iter().map(|row| {
            let first_term = shared_terms.len() as u32;
            shared_terms.extend(row.shared_terms.into_iter().map(|term| terms.of(term)));
            TestSubjectLink {
                test: paths.of(row.test_path),
                subject: paths.of(row.subject_path),
                first_term,
                term_count: shared_terms.len() as u32 - first_term,
                score_hint: row.score_hint,
                flags: row.flags,
            }
        });
        let links = links.collect();
        Self {
            paths: paths.into_texts(),
            terms: terms.into_texts(),
            shared_terms: shared_terms.into_boxed_slice(),
            links,
        }
    }
}

/// Links that were not stored, as a single block.
impl From<Vec<StoredTestSubjectProjection>> for TestSubjects {
    fn from(rows: Vec<StoredTestSubjectProjection>) -> Self {
        vec![TestSubjectBlock::from(rows)].into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_links_are_those_of_the_rows_they_come_from() {
        let row =
            |test: &str, subject: &str, terms: &[&str], score_hint| StoredTestSubjectProjection {
                test_path: test.to_owned(),
                subject_path: subject.to_owned(),
                shared_terms: terms.iter().map(|term| (*term).to_owned()).collect(),
                score_hint,
                flags: TestSubjectProjectionFlags {
                    exact_stem_match: score_hint == 9,
                    ..Default::default()
                },
            };
        let rows = vec![
            row("tests/loader.rs", "src/loader.rs", &["loader", "file"], 9),
            row("tests/loader.rs", "src/tests/loader.rs", &[], 2),
            row("tests/parser.rs", "src/parser.rs", &["parser"], 7),
            // The subject of one test can be a test of something else.
            row(
                "tests/util.rs",
                "tests/loader.rs",
                &["file", "util", "loader"],
                1,
            ),
        ];
        let block = TestSubjectBlock::from(rows.clone());
        assert_eq!(block.rows().collect::<Vec<_>>(), rows);
        assert_eq!(
            block.terms().collect::<Vec<_>>(),
            ["loader", "file", "parser", "util"]
        );
    }
}
