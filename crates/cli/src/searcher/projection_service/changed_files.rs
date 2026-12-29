//! Rows of files that changed since the last index run, read from the files themselves.
//!
//! What a file contributes on its own (terms, anchors, path classes) depends only on its path and
//! bytes, so it can be read at query time and is the same as an index run would store. A file is
//! read when a question first needs it, because a branch switch can change thousands. Relations
//! that follow from file names are rebuilt when files were added or removed. Relations that follow
//! from the content of files stay as the last index run stored them.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use rayon::prelude::*;

use crate::domain::FriggResult;
use crate::indexer::FileMetadataDigest;
use crate::storage::{
    FileRow, PathAnchorSketchProjection, PathRelationProjection, PathSurfaceTermProjection,
    ProjectionRows, SubtreeCoverageProjection,
};

use super::super::candidates::ListedFiles;
use super::super::file_pieces::FilePiecesStore;
use super::super::lexical_channel::HybridPathWitnessQueryContext;
use super::super::overlay_projection::{
    StoredTestSubjectProjection, build_entrypoint_surface_projection_records_from_paths,
    decode_entrypoint_surface_projection_records, link_tests_to_subjects,
};
use super::super::path_witness_projection::{
    build_path_witness_projection_records_from_paths, decode_path_witness_projection_records,
};
use super::super::retrieval_projection::{
    FileRows, build_path_relation_projection_records, build_subtree_coverage_projection_records,
    file_may_have_terms, normalize_path_relation_projection_records, read_file_rows,
    scip_anchors_by_path, words_in_any_case,
};
use super::super::types::SearchCandidateFiles;
use super::ProjectionStoreService;

/// A syntax tree takes many times the memory of its file. When every thread parses a large file, the
/// trees add up to hundreds of megabytes, so only a few threads do.
const LARGE_FILE_BYTES: u64 = 200_000;
const LARGE_FILES_AT_ONCE: usize = 3;
/// Reading this many files leaves enough freed memory behind to be worth 10 ms for returning it.
const TRIM_AFTER_FILES: usize = 500;

/// How the files of a repository differ from the snapshot in use.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct FileChanges {
    pub(crate) snapshot_id: String,
    /// New files and files with other content, with the hash of what they contain now.
    pub(crate) changed: Vec<(String, String)>,
    /// Every file of the repository, when files were added or removed.
    pub(crate) all_paths: Option<Vec<String>>,
}

/// Changes to the files of a repository and the rows that follow from them.
#[derive(Debug, Default)]
pub(crate) struct ChangedFiles {
    repository_id: String,
    root: PathBuf,
    changes: FileChanges,
    /// Rows of each changed file, once a question needed them.
    files: BTreeMap<String, OnceLock<FileRows>>,
    scip_anchors: OnceLock<BTreeMap<String, Vec<PathAnchorSketchProjection>>>,
    links: OnceLock<Option<FileLinks>>,
}

/// The rows follow from the changes.
impl PartialEq for ChangedFiles {
    fn eq(&self, other: &Self) -> bool {
        self.changes == other.changes
    }
}

impl Eq for ChangedFiles {}

/// Rows about several files, for the files that exist now.
#[derive(Debug)]
pub(super) struct FileLinks {
    pub(super) test_subjects: Arc<ProjectionRows<StoredTestSubjectProjection>>,
    pub(super) coverage: Arc<ProjectionRows<SubtreeCoverageProjection>>,
    pub(super) relations: Arc<ProjectionRows<PathRelationProjection>>,
}

impl ChangedFiles {
    fn new(repository_id: &str, root: &Path, changes: FileChanges) -> Self {
        Self {
            repository_id: repository_id.to_owned(),
            root: root.to_path_buf(),
            files: changes
                .changed
                .iter()
                .map(|(path, _)| (path.clone(), OnceLock::new()))
                .collect(),
            changes,
            ..Self::default()
        }
    }

    /// Whether files were added or removed and nobody has rebuilt the links yet.
    pub(super) fn needs_links(&self) -> bool {
        self.changes.all_paths.is_some() && self.links.get().is_none()
    }

    /// Returns `None` when the snapshot has the same files, so its own rows are right.
    pub(super) fn links(
        &self,
        relations_from_content: impl FnOnce() -> Option<Vec<PathRelationProjection>>,
    ) -> Option<&FileLinks> {
        let all_paths = self.changes.all_paths.as_ref()?;
        if self.links.get().is_none() {
            // Later questions try again when the relations cannot be loaded.
            let relations = relations_from_content()?;
            self.links
                .get_or_init(|| build_file_links(all_paths, relations).ok());
        }
        self.links.get()?.as_ref()
    }

    /// Reads the changed files whose terms can match one of `words`, on all threads, and returns the
    /// others that nobody has read yet.
    fn read_matching(&self, words: &[&str]) -> HashSet<String> {
        let unread = self.files.iter().filter(|(_, rows)| rows.get().is_none());
        let unread = unread.collect::<Vec<_>>();
        if words.is_empty() {
            return unread.into_iter().map(|(path, _)| path.clone()).collect();
        }
        let Some(pattern) = words_in_any_case(words) else {
            self.read_files(unread);
            return HashSet::new();
        };
        let (matching, others) = unread
            .into_par_iter()
            .with_max_len(8)
            .partition::<Vec<_>, Vec<_>, _>(|(path, _)| {
                file_may_have_terms(&self.root, path, words, &pattern)
            });
        self.read_files(matching);
        others.into_iter().map(|(path, _)| path.clone()).collect()
    }

    fn read_files(&self, files: Vec<(&String, &OnceLock<FileRows>)>) {
        let mut large = Vec::new();
        let mut others = Vec::new();
        for (path, rows) in files {
            match self.root.join(path).metadata() {
                Ok(file) if file.len() >= LARGE_FILE_BYTES => {
                    large.push((file.len(), path, rows));
                }
                _ => others.push((path, rows)),
            }
        }
        if large.is_empty() && others.is_empty() {
            return;
        }
        // The anchors must be there before rayon gets the files. Whoever loads them holds a lock and
        // needs rayon for it. If all workers waited for that lock in `read`, nobody could do that
        // work, and every search in the process would hang.
        self.scip_anchors();
        let is_heavy = large.len() + others.len() >= TRIM_AFTER_FILES;
        if is_heavy {
            trim_heap();
        }
        large.sort_by_key(|(bytes, ..)| Reverse(*bytes));
        rayon::join(
            || {
                (0..LARGE_FILES_AT_ONCE)
                    .into_par_iter()
                    .with_max_len(1)
                    .for_each(|first| {
                        for (_, path, rows) in large.iter().skip(first).step_by(LARGE_FILES_AT_ONCE)
                        {
                            self.read(path, rows);
                        }
                    });
            },
            || {
                others
                    .par_iter()
                    .with_max_len(8)
                    .for_each(|(path, rows)| _ = self.read(path, rows));
            },
        );
        if is_heavy {
            trim_heap();
        }
    }

    /// The files among `paths` that define a symbol with exactly this name now. All of them have
    /// changed.
    pub(crate) fn files_that_define<'p>(
        &self,
        name: &str,
        paths: &BTreeSet<&'p str>,
    ) -> Vec<&'p str> {
        let files = paths
            .iter()
            .filter_map(|path| self.files.get_key_value(*path));
        self.read_files(files.filter(|(_, rows)| rows.get().is_none()).collect());
        let defines = |path: &&str| {
            let rows = self.files.get(*path).map(|rows| self.read(path, rows));
            rows.is_some_and(|rows| rows.symbol_names.iter().any(|known| known == name))
        };
        paths.iter().copied().filter(defines).collect()
    }

    /// Whether the file is new or has other content.
    pub(crate) fn contains(&self, path: &str) -> bool {
        self.files.contains_key(path)
    }

    pub(super) fn paths(&self) -> impl Iterator<Item = &str> {
        self.files.keys().map(String::as_str)
    }

    fn read<'a>(&self, path: &str, rows: &'a OnceLock<FileRows>) -> &'a FileRows {
        rows.get_or_init(|| {
            let scip_anchors = self.scip_anchors().get(path);
            let scip_anchors = scip_anchors.map_or(&[][..], Vec::as_slice);
            read_file_rows(&self.root, path, scip_anchors)
        })
    }

    fn scip_anchors(&self) -> &BTreeMap<String, Vec<PathAnchorSketchProjection>> {
        self.scip_anchors
            .get_or_init(|| scip_anchors_by_path(&self.repository_id, &self.root, self.paths()))
    }
}

impl ProjectionStoreService {
    /// Returns `changes` with the rows that earlier questions read, if nothing changed since.
    ///
    /// A branch switch can change thousands of files, and reading them takes seconds.
    pub(crate) fn share_changed_files(
        &self,
        repository_id: &str,
        storage_repository_id: &str,
        root: &Path,
        changes: FileChanges,
    ) -> Arc<ChangedFiles> {
        let mut shared = lock(&self.changed_files);
        if let Some(earlier) = shared.get(repository_id)
            && earlier.changes == changes
        {
            return Arc::clone(earlier);
        }
        let current = Arc::new(ChangedFiles::new(storage_repository_id, root, changes));
        shared.insert(repository_id.to_owned(), Arc::clone(&current));
        current
    }

    /// Whether files had changed when the last question looked.
    pub(crate) fn has_changed_files(&self, repository_id: &str) -> bool {
        lock(&self.changed_files).contains_key(repository_id)
    }

    /// The files of a repository in the order of an answer. Every question starts from this list, so it
    /// is made anew only when files were added or removed.
    pub(crate) fn listed_files(
        &self,
        repository_id: &str,
        root: &Path,
        files: &Arc<Vec<FileMetadataDigest>>,
    ) -> SearchCandidateFiles {
        // Held while a list is made, so that questions asked at once share it.
        let mut lists = lock(&self.listed_files);
        let made_from = Arc::downgrade(files);
        let listed = match lists.remove(repository_id) {
            Some((last_made_from, listed))
                if last_made_from.ptr_eq(&made_from) || listed.is_of(files) =>
            {
                listed
            }
            last => {
                let listed = ListedFiles::new(root, files);
                if let Some((_, last)) = last {
                    FilePiecesStore::of_process().forget_unlisted(&last.files);
                }
                listed
            }
        };
        let files = Arc::clone(&listed.files);
        lists.insert(repository_id.to_owned(), (made_from, listed));
        files
    }

    pub(super) fn forget_listed_files(&self, repository_id: &str) {
        lock(&self.listed_files).remove(repository_id);
    }

    /// Frees the rows of changed files, for a repository whose files are all indexed.
    pub(crate) fn forget_changed_files(&self, repository_id: &str) {
        lock(&self.changed_files).remove(repository_id);
    }
}

fn trim_heap() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    crate::heap_trim::trim();
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn build_file_links(
    paths: &[String],
    relations_from_content: Vec<PathRelationProjection>,
) -> FriggResult<FileLinks> {
    let path_witness = decode_path_witness_projection_records(
        &build_path_witness_projection_records_from_paths(paths),
    );
    let test_subjects = link_tests_to_subjects(&path_witness);
    let entrypoints = decode_entrypoint_surface_projection_records(
        &build_entrypoint_surface_projection_records_from_paths(paths),
    )?;
    let mut relations =
        build_path_relation_projection_records(&path_witness, &test_subjects, &entrypoints);
    let existing = paths.iter().map(String::as_str).collect::<HashSet<_>>();
    relations.extend(relations_from_content.into_iter().filter(|relation| {
        existing.contains(relation.src_path.as_str())
            && existing.contains(relation.dst_path.as_str())
    }));
    normalize_path_relation_projection_records(&mut relations);
    Ok(FileLinks {
        test_subjects: Arc::new(test_subjects.into()),
        coverage: Arc::new(build_subtree_coverage_projection_records(&path_witness).into()),
        relations: Arc::new(relations.into()),
    })
}

/// Stored rows by path, with those of changed files in front.
#[derive(Clone)]
pub(in crate::searcher) struct RowsByPath<T> {
    changed: Arc<ChangedFiles>,
    row_of_file: fn(&FileRows) -> &T,
    stored: Arc<ProjectionRows<T>>,
}

impl<T: FileRow> RowsByPath<T> {
    /// Reads a changed file on first use.
    pub(in crate::searcher) fn get(&self, path: &str) -> Option<&T> {
        match self.changed.files.get(path) {
            Some(rows) => Some((self.row_of_file)(self.changed.read(path, rows))),
            None => self.stored.of_file(path),
        }
    }
}

impl RowsByPath<PathSurfaceTermProjection> {
    pub(in crate::searcher) fn surface_terms(
        changed: Arc<ChangedFiles>,
        stored: Arc<ProjectionRows<PathSurfaceTermProjection>>,
    ) -> Self {
        Self {
            changed,
            row_of_file: |rows| &rows.surface_terms,
            stored,
        }
    }

    pub(in crate::searcher) fn for_question(
        self,
        query_context: &HybridPathWitnessQueryContext,
    ) -> QuestionTerms {
        let words = query_context.query_overlap_terms.iter();
        let words = words.chain(&query_context.exact_terms).map(String::as_str);
        QuestionTerms {
            without_match: self.changed.read_matching(&words.collect::<Vec<_>>()),
            rows: self,
        }
    }
}

static NO_TERMS: PathSurfaceTermProjection = PathSurfaceTermProjection {
    path: String::new(),
    term_weights: BTreeMap::new(),
    exact_terms: Vec::new(),
};

/// Surface terms by path, for one question.
///
/// A branch switch can change thousands of files, and parsing them takes seconds. A file whose text
/// has no word of the question cannot match it, so it is not parsed and seems to have no terms.
pub(in crate::searcher) struct QuestionTerms {
    rows: RowsByPath<PathSurfaceTermProjection>,
    without_match: HashSet<String>,
}

impl QuestionTerms {
    pub(in crate::searcher) fn get(&self, path: &str) -> Option<&PathSurfaceTermProjection> {
        if self.without_match.contains(path) {
            Some(&NO_TERMS)
        } else {
            self.rows.get(path)
        }
    }
}

impl RowsByPath<Vec<PathAnchorSketchProjection>> {
    pub(super) fn anchors(
        changed: Arc<ChangedFiles>,
        stored: Arc<ProjectionRows<Vec<PathAnchorSketchProjection>>>,
    ) -> Self {
        Self {
            changed,
            row_of_file: |rows| &rows.anchors,
            stored,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io::{self, Write};
    use std::sync::{Barrier, mpsc};
    use std::thread;
    use std::time::Duration;

    use super::*;

    #[test]
    fn questions_that_load_scip_anchors_at_once_do_not_wait_for_each_other_forever() {
        let root = std::env::temp_dir().join(format!("frigg-scip-anchors-{}", std::process::id()));
        fs::create_dir_all(root.join(".frigg/scip")).expect("the directory should be created");
        // Loading takes a few milliseconds, so that all workers can arrive in the meantime.
        let symbols = (0..4_000)
            .map(|n| format!(r#"{{"symbol": "pkg step_{n}().", "display_name": "step_{n}"}}"#))
            .collect::<Vec<_>>()
            .join(",");
        let index =
            format!(r#"{{"documents": [{{"relative_path": "0.rs", "symbols": [{symbols}]}}]}}"#);
        fs::write(root.join(".frigg/scip/index.json"), index).expect("the index should be written");
        let changes = FileChanges {
            changed: (0..rayon::current_num_threads() * 8)
                .map(|n| (format!("{n}.rs"), String::new()))
                .collect(),
            ..FileChanges::default()
        };

        for _ in 0..20 {
            let changed = Arc::new(ChangedFiles::new("repo-001", &root, changes.clone()));
            let start = Arc::new(Barrier::new(4));
            let (done, finished) = mpsc::channel();
            for question in 0..4 {
                let (changed, start, done) = (changed.clone(), start.clone(), done.clone());
                thread::spawn(move || {
                    start.wait();
                    if question < 2 {
                        let path = format!("{question}.rs");
                        changed.read(&path, &changed.files[&path]);
                    } else {
                        changed.read_files(changed.files.iter().collect());
                    }
                    let _ = done.send(());
                });
            }
            for _ in 0..4 {
                if finished.recv_timeout(Duration::from_secs(60)).is_err() {
                    // The workers never come back, so every other test that needs them would hang.
                    // The test runner holds back what `eprintln!` prints, and the abort drops it.
                    let _ = writeln!(io::stderr(), "questions about changed files hang");
                    std::process::abort();
                }
            }
        }
        let _ = fs::remove_dir_all(root);
    }
}
