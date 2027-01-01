//! Symbol navigation over heuristic relations and repository-scoped SCIP occurrences.
//! Heuristic nodes use stable extraction ids; precise lookups use SCIP symbol strings.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::Path;
use std::sync::Arc;

use thiserror::Error;

mod heuristic_graph;
mod precise_graph;
mod precise_store;
mod scip_support;
mod string_table;
mod symbol_table;
pub use frigg_scip_codec::{self as scip, SCIP_SYMBOL_ROLE_DEFINITION};
use heuristic_graph::HeuristicGraph;
pub(crate) use precise_graph::{is_open_in_own_index, is_symbol_of_own_index};
use precise_store::{PreciseRepository, symbol_tail};
pub use scip_support::ScipOverlay;
pub(crate) use scip_support::scip_index_covers;
pub(crate) use string_table::{Interner, TableFull};

/// In-memory symbol node keyed by stable symbol id for graph navigation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SymbolNode {
    pub symbol_id: String,
    pub repository_id: String,
    pub display_name: String,
    pub kind: String,
    pub path: String,
    pub line: usize,
}

impl SymbolNode {
    /// `line` is the one-based declaration line in `path`.
    pub fn new(
        symbol_id: impl Into<String>,
        repository_id: impl Into<String>,
        display_name: impl Into<String>,
        kind: impl Into<String>,
        path: impl Into<String>,
        line: usize,
    ) -> Self {
        Self {
            symbol_id: symbol_id.into(),
            repository_id: repository_id.into(),
            display_name: display_name.into(),
            kind: kind.into(),
            path: path.into(),
            line,
        }
    }
}

/// Directed relation inferred from source or file structure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RelationKind {
    DefinedIn,
    RefersTo,
    Calls,
    Implements,
    Extends,
    Contains,
}

impl RelationKind {
    /// Wire/log label for this heuristic relation (`defined_in`, `calls`, …).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::DefinedIn => "defined_in",
            Self::RefersTo => "refers_to",
            Self::Calls => "calls",
            Self::Implements => "implements",
            Self::Extends => "extends",
            Self::Contains => "contains",
        }
    }
}

impl std::fmt::Display for RelationKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.as_str())
    }
}

/// Directed heuristic relation edge between two registered symbol nodes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SymbolRelation {
    pub from_symbol: String,
    pub to_symbol: String,
    pub relation: RelationKind,
}

/// Neighbor symbol returned from graph traversal with its connecting relation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdjacentSymbol {
    pub relation: RelationKind,
    pub symbol: SymbolNode,
}

/// Confidence tier assigned to heuristic symbol relations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum HeuristicConfidence {
    Low,
    Medium,
    High,
}

impl HeuristicConfidence {
    /// Wire/log label for this confidence tier (`low` / `medium` / `high`).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }

    /// Semantic references outrank containment and file membership.
    pub fn from_relation(relation: RelationKind) -> Self {
        match relation {
            RelationKind::Calls
            | RelationKind::RefersTo
            | RelationKind::Implements
            | RelationKind::Extends => Self::High,
            RelationKind::Contains => Self::Medium,
            RelationKind::DefinedIn => Self::Low,
        }
    }

    fn rank(self) -> u8 {
        match self {
            Self::High => 3,
            Self::Medium => 2,
            Self::Low => 1,
        }
    }
}

impl std::fmt::Display for HeuristicConfidence {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.as_str())
    }
}

/// Ranked evidence for a potential reference, not a confirmed SCIP occurrence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeuristicRelationHint {
    pub source_symbol: SymbolNode,
    pub target_symbol: SymbolNode,
    pub relation: RelationKind,
    pub confidence: HeuristicConfidence,
}

/// A single SCIP relationship flag. One wire record may yield several kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PreciseRelationshipKind {
    Definition,
    Reference,
    Implementation,
    TypeDefinition,
}

impl PreciseRelationshipKind {
    /// Wire/log label for this precise relationship kind.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Definition => "definition",
            Self::Reference => "reference",
            Self::Implementation => "implementation",
            Self::TypeDefinition => "type_definition",
        }
    }
}

impl std::fmt::Display for PreciseRelationshipKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.as_str())
    }
}

/// One-based graph coordinates converted from zero-based SCIP ranges. Cursor matching
/// includes the otherwise exclusive end position.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PreciseRange {
    pub start_line: usize,
    pub start_column: usize,
    pub end_line: usize,
    pub end_column: usize,
}

impl PreciseRange {
    /// Excludes empty and multiline ranges commonly used for file definitions.
    pub(crate) fn is_name(&self) -> bool {
        self.start_line == self.end_line && self.start_column < self.end_column
    }
}

/// Precise symbol metadata keyed by repository and SCIP symbol identifier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreciseSymbolRecord {
    pub repository_id: String,
    pub symbol: String,
    pub display_name: String,
    pub kind: String,
}

/// Precise symbol occurrence with repository path coordinates and SCIP roles.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreciseOccurrenceRecord {
    pub repository_id: String,
    pub path: String,
    pub symbol: String,
    pub range: PreciseRange,
    pub symbol_roles: u32,
}

impl PreciseOccurrenceRecord {
    pub fn is_definition(&self) -> bool {
        (self.symbol_roles & SCIP_SYMBOL_ROLE_DEFINITION) != 0
    }

    /// Without a column, any line in the inclusive line range matches.
    pub fn contains_location(&self, line: usize, column: Option<usize>) -> bool {
        if line < self.range.start_line || line > self.range.end_line {
            return false;
        }
        let Some(column) = column else {
            return true;
        };
        if line == self.range.start_line && column < self.range.start_column {
            return false;
        }
        if line == self.range.end_line && column > self.range.end_column {
            return false;
        }
        true
    }
}

/// Precise directed relationship between two SCIP symbol identifiers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreciseRelationshipRecord {
    pub repository_id: String,
    pub from_symbol: String,
    pub to_symbol: String,
    pub kind: PreciseRelationshipKind,
}

/// SCIP local numbers are unique only within a document.
pub(crate) fn is_local_symbol(symbol: &str) -> bool {
    symbol.starts_with("local ")
}

/// Extracts the path from a file-qualified local id such as `local src/lib.rs:local 3`.
pub(crate) fn local_symbol_file(symbol: &str) -> Option<&str> {
    let (file, _) = symbol.strip_prefix("local ")?.rsplit_once(":local ")?;
    Some(file)
}

/// Extract the terminal identifier token from a SCIP/display symbol string for navigation matching.
pub(crate) fn precise_navigation_identifier(raw: &str) -> Option<&str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    let terminal = trimmed
        .trim_end_matches(['.', '#', '/', ':', '$'])
        .rsplit(['#', '/', '.', ':', '$'])
        .find(|segment| !segment.is_empty())
        .unwrap_or(trimmed);
    let identifier = terminal
        .trim_matches(|character: char| matches!(character, '`' | '\'' | '"'))
        .split(['(', '<', ':'])
        .next()
        .unwrap_or(terminal)
        .trim_matches(|character: char| matches!(character, '`' | '\'' | '"'))
        .trim_end_matches(['.', '#', ':', ')', '>'])
        .trim();

    if identifier.is_empty() {
        None
    } else {
        Some(identifier)
    }
}

/// Cardinality summary for precise symbol graph records currently loaded.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PreciseGraphCounts {
    pub symbols: usize,
    pub occurrences: usize,
    pub relationships: usize,
}

/// Counts processed for one artifact, not the net change in graph size after merging.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScipIngestSummary {
    pub artifact_label: String,
    pub documents_ingested: usize,
    pub symbols_upserted: usize,
    pub occurrences_upserted: usize,
    pub relationships_upserted: usize,
}

/// Per-artifact SCIP ingest limits. Elapsed time is checked cooperatively.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScipResourceBudgets {
    pub max_payload_bytes: usize,
    pub max_documents: usize,
    pub max_elapsed_ms: u64,
}

impl ScipResourceBudgets {
    /// Removes configured limits, not the graph's 32-bit storage limits.
    pub const fn unbounded() -> Self {
        Self {
            max_payload_bytes: usize::MAX,
            max_documents: usize::MAX,
            max_elapsed_ms: u64::MAX,
        }
    }
}

impl Default for ScipResourceBudgets {
    fn default() -> Self {
        Self::unbounded()
    }
}

/// Stable invalid-input code for SCIP decode and normalization failures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScipInvalidInputCode {
    JsonDecode,
    ProtobufDecode,
    MissingDocumentPath,
    InvalidDocumentPath,
    MissingSymbol,
    InvalidRange,
    InvalidRelationship,
}

impl ScipInvalidInputCode {
    /// Stable diagnostic code string for logs and structured error surfaces.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::JsonDecode => "json_decode",
            Self::ProtobufDecode => "protobuf_decode",
            Self::MissingDocumentPath => "missing_document_path",
            Self::InvalidDocumentPath => "invalid_document_path",
            Self::MissingSymbol => "missing_symbol",
            Self::InvalidRange => "invalid_range",
            Self::InvalidRelationship => "invalid_relationship",
        }
    }
}

impl std::fmt::Display for ScipInvalidInputCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.as_str())
    }
}

/// Structured invalid-input diagnostic emitted during SCIP ingest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScipInvalidInputDiagnostic {
    pub artifact_label: String,
    pub code: ScipInvalidInputCode,
    pub message: String,
    pub line: Option<usize>,
    pub column: Option<usize>,
}

impl std::fmt::Display for ScipInvalidInputDiagnostic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match (self.line, self.column) {
            (Some(line), Some(column)) => write!(
                f,
                "scip invalid input ({}): {} at line {line}, column {column}",
                self.code, self.message
            ),
            _ => write!(f, "scip invalid input ({}): {}", self.code, self.message),
        }
    }
}

/// Resource budget dimension exceeded during SCIP ingest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScipResourceBudgetCode {
    PayloadBytes,
    Documents,
    ElapsedMs,
}

impl ScipResourceBudgetCode {
    /// Stable diagnostic code string for which budget dimension was exceeded.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PayloadBytes => "payload_bytes",
            Self::Documents => "documents",
            Self::ElapsedMs => "elapsed_ms",
        }
    }
}

impl std::fmt::Display for ScipResourceBudgetCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.as_str())
    }
}

/// Structured resource-budget diagnostic emitted during SCIP ingest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScipResourceBudgetDiagnostic {
    pub artifact_label: String,
    pub code: ScipResourceBudgetCode,
    pub message: String,
    pub limit: u64,
    pub actual: u64,
}

impl std::fmt::Display for ScipResourceBudgetDiagnostic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "scip resource budget exceeded ({}): {} (actual={}, limit={})",
            self.code, self.message, self.actual, self.limit
        )
    }
}

/// Distinguishes I/O failures from malformed input and exhausted ingest budgets.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum ScipIngestError {
    #[error("{diagnostic}")]
    InvalidInput {
        diagnostic: ScipInvalidInputDiagnostic,
    },
    #[error("{diagnostic}")]
    ResourceBudgetExceeded {
        diagnostic: ScipResourceBudgetDiagnostic,
    },
    #[error("cannot read scip artifact '{artifact_label}': {message}")]
    ReadFailed {
        artifact_label: String,
        message: String,
    },
}

pub type ScipIngestResult<T> = Result<T, ScipIngestError>;

/// Selects the decoder for a SCIP artifact. Ingest does not auto-detect the format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScipEncoding {
    /// Frigg's JSON representation using SCIP field names.
    Json,
    /// The protobuf form that SCIP indexers write.
    Protobuf,
}

/// Failure modes for heuristic symbol graph mutation and traversal.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum SymbolGraphError {
    #[error("symbol graph relation insertion failed: unknown from symbol '{0}'")]
    UnknownFromSymbol(String),

    #[error("symbol graph relation insertion failed: unknown to symbol '{0}'")]
    UnknownToSymbol(String),
}

pub type SymbolGraphResult<T> = Result<T, SymbolGraphError>;

/// Heuristic and precise navigation data with independent lifetimes. Cloning copies
/// the heuristic graph but shares SCIP parts until an update needs a private copy.
#[derive(Debug, Clone, Default)]
pub struct SymbolGraph {
    heuristic: HeuristicGraph,
    precise: BTreeMap<String, Vec<Arc<PreciseRepository>>>,
}

impl SymbolGraph {
    /// Opens the repository's first SCIP part for merging. Call [`ScipOverlay::finish`]
    /// to put it back in the graph, even if an artifact fails to load.
    pub fn scip_overlay(&mut self, repository_id: &str) -> ScipOverlay<'_> {
        let parts = self.precise.entry(repository_id.to_owned()).or_default();
        if parts.is_empty() {
            parts.push(Arc::default());
        }
        ScipOverlay::new(Arc::make_mut(&mut parts[0]))
    }

    /// Shares SCIP parts without copying records or including heuristic nodes.
    /// Files and symbols must be disjoint within each repository: exact file and
    /// symbol lookups stop at the first matching part.
    pub(crate) fn sharing_precise_data<'g>(graphs: impl IntoIterator<Item = &'g Self>) -> Self {
        let mut shared = Self::default();
        for (repository_id, parts) in graphs.into_iter().flat_map(|graph| &graph.precise) {
            let all = shared.precise.entry(repository_id.clone()).or_default();
            all.extend(parts.iter().cloned());
        }
        shared
    }

    /// Incremental update for Frigg-generated indexes. Both inputs must contain a single
    /// part for this repository. `None` requires a complete reload.
    pub(crate) fn with_documents_of(
        mut self,
        repository_id: &str,
        mut newer: Self,
        outdated: &HashSet<String>,
    ) -> Option<Self> {
        let parts = self.precise.get_mut(repository_id)?;
        let newer = newer.precise.remove(repository_id)?.pop()?;
        let data = Arc::unwrap_or_clone(parts.pop()?).with_documents_of(&newer, outdated)?;
        parts.push(Arc::new(data));
        Some(self)
    }
}

#[cfg(test)]
mod tests;
