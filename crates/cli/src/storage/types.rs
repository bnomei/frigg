//! Storage record types for manifests, semantic chunks, and retrieval projections.
//!
//! Serde-stable record shapes exchanged between indexing, storage replace paths, and searcher
//! projection loads; no runtime policy lives here.

use std::collections::BTreeSet;

use super::*;

/// Single file row in a repository manifest snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManifestEntry {
    pub path: String,
    pub sha256: String,
    pub size_bytes: u64,
    pub mtime_ns: Option<u64>,
}

/// Full manifest snapshot with content hashes for a repository epoch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepositoryManifestSnapshot {
    pub repository_id: String,
    pub snapshot_id: String,
    pub entries: Vec<ManifestEntry>,
}

/// Manifest metadata row without content hash, used for freshness and context summaries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManifestMetadataEntry {
    pub path: String,
    pub size_bytes: u64,
    pub mtime_ns: Option<u64>,
}

/// Manifest metadata snapshot keyed by repository and snapshot id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepositoryManifestMetadataSnapshot {
    pub repository_id: String,
    pub snapshot_id: String,
    pub entries: Vec<ManifestMetadataEntry>,
}

/// Semantic chunk with embedding payload persisted for a repository model partition.
#[derive(Debug, Clone, PartialEq)]
pub struct SemanticChunkEmbeddingRecord {
    pub chunk_id: String,
    pub repository_id: String,
    pub snapshot_id: String,
    pub path: String,
    pub language: String,
    pub chunk_index: usize,
    pub start_line: usize,
    pub end_line: usize,
    pub provider: String,
    pub model: String,
    pub trace_id: Option<String>,
    pub content_hash_blake3: String,
    pub content_text: String,
    pub embedding: Vec<f32>,
}

/// Semantic chunk projection containing path coordinates and embedding vector only.
#[derive(Debug, Clone, PartialEq)]
pub struct SemanticChunkEmbeddingProjection {
    pub chunk_id: String,
    pub repository_id: String,
    pub snapshot_id: String,
    pub path: String,
    pub language: String,
    pub start_line: usize,
    pub end_line: usize,
    pub embedding: Vec<f32>,
}

/// Vector search match for a semantic chunk within a repository snapshot partition.
#[derive(Debug, Clone, PartialEq)]
pub struct SemanticChunkVectorMatch {
    pub chunk_id: String,
    pub repository_id: String,
    pub snapshot_id: String,
    pub distance: f32,
}

/// Semantic chunk text payload loaded after vector or id-based recall.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemanticChunkPayload {
    pub chunk_id: String,
    pub path: String,
    pub language: String,
    pub start_line: usize,
    pub end_line: usize,
    pub content_text: String,
}

/// Truncated semantic chunk preview used by bounded response surfaces.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SemanticChunkPreview {
    pub chunk_id: String,
    pub path: String,
    pub language: String,
    pub start_line: usize,
    pub end_line: usize,
    pub preview_text: String,
}

/// Path-surface witness row used by lexical and hybrid retrieval.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathWitnessProjection {
    pub path: String,
    pub path_class: PathClass,
    pub source_class: SourceClass,
    pub file_stem: String,
    pub path_terms: Vec<String>,
    pub subtree_root: Option<String>,
    pub family_bits: u64,
    pub flag_bits: u64,
    pub heuristic_version: i64,
}

/// Test-to-subject linkage projection used by witness-focused retrieval.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestSubjectProjection {
    pub test_path: String,
    pub subject_path: String,
    pub shared_terms: Vec<String>,
    pub score_hint: usize,
}

/// Entrypoint surface projection for onboarding and build-flow retrieval.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntrypointSurfaceProjection {
    pub path: String,
    pub path_class: PathClass,
    pub source_class: SourceClass,
    pub path_terms: Vec<String>,
    pub surface_terms: Vec<String>,
}

/// Header row describing one retrieval projection family in a snapshot bundle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetrievalProjectionHeadRecord {
    pub family: String,
    pub heuristic_version: i64,
    pub row_count: usize,
}

/// Path-to-path relation projection derived from graph or heuristic evidence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathRelationProjection {
    pub src_path: String,
    pub dst_path: String,
    pub relation_kind: String,
    pub evidence_source: String,
    pub src_family_bits: u64,
    pub dst_family_bits: u64,
    pub shared_terms: Vec<String>,
    pub score_hint: usize,
}

/// Subtree coverage summary used to rank repository-area candidates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubtreeCoverageProjection {
    pub subtree_root: String,
    pub family: String,
    pub path_count: usize,
    pub exemplar_path: String,
    pub exemplar_score_hint: usize,
}

/// Weighted path-surface term projection for lexical witness recall.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathSurfaceTermProjection {
    pub path: String,
    pub term_weights: BTreeMap<String, u16>,
    pub exact_terms: Vec<String>,
}

/// Path anchor sketch projection used for exact-anchor-biased retrieval.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathAnchorSketchProjection {
    pub path: String,
    pub anchor_rank: usize,
    pub line: usize,
    pub anchor_kind: String,
    pub excerpt: String,
    pub terms: Vec<String>,
    pub score_hint: usize,
}

/// Encoded extraction results of one source file and the content they were made from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SourceFactsRecord {
    pub path: String,
    pub content_key: String,
    pub facts: Vec<u8>,
}

/// Names that link a PHP or Blade file to others, as short hashes that ignore case.
///
/// They tell which files an edit can affect. Two names with the same hash only make an index run look
/// at a file for nothing.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct LinkNames {
    /// Names that other files can refer to.
    pub declared: Vec<u32>,
    /// Names that the file refers to.
    pub used: Vec<u32>,
}

/// Atomic bundle of retrieval projection families written per manifest snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RetrievalProjectionBundle {
    /// Names the SCIP files the rows were built from. Empty without any.
    pub scip_key: String,
    /// Files that changed after the file list of the snapshot was made and before they were read, so
    /// their rows are of another text.
    pub outdated_paths: Vec<String>,
    /// Files whose relations are in `path_relations`, if these have no head because they are not those
    /// of all files.
    pub relation_sources: BTreeSet<String>,
    /// New and removed files, if `path_witness` and `entrypoint_surface` have no head because they are
    /// only those of new files. `test_subject` has none then either without one for `path_relations`.
    pub changed_paths: BTreeSet<String>,
    pub heads: Vec<RetrievalProjectionHeadRecord>,
    pub path_witness: Vec<PathWitnessProjection>,
    pub test_subject: Vec<TestSubjectProjection>,
    pub entrypoint_surface: Vec<EntrypointSurfaceProjection>,
    pub path_relations: Vec<PathRelationProjection>,
    pub subtree_coverage: Vec<SubtreeCoverageProjection>,
    pub path_surface_terms: Vec<PathSurfaceTermProjection>,
    pub path_anchor_sketches: Vec<PathAnchorSketchProjection>,
}

/// Live semantic corpus head for a repository provider-model partition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemanticHeadRecord {
    pub repository_id: String,
    pub provider: String,
    pub model: String,
    pub covered_snapshot_id: String,
    pub live_chunk_count: usize,
    pub last_refresh_reason: Option<String>,
}

/// Audit summary for semantic rows and retained manifest snapshots.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemanticStorageHealth {
    pub repository_id: String,
    pub provider: String,
    pub model: String,
    pub covered_snapshot_id: Option<String>,
    pub live_chunk_rows: usize,
    pub live_embedding_rows: usize,
    pub retained_manifest_snapshots: usize,
    /// Whether every chunk has an embedding that the vector scan can compare.
    pub embeddings_valid: bool,
}
