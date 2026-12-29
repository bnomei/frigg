//! Symbol and relation graph facilities used to power navigation-style retrieval. The graph
//! combines heuristic repository analysis with precise SCIP ingest so MCP tools and search flows
//! can ask structure-aware questions through one reusable substrate.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::Path;
use std::sync::Arc;

use thiserror::Error;

mod heuristic_graph;
mod precise_graph;
mod precise_store;
pub mod scip;
mod scip_support;
mod string_table;
mod symbol_table;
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
    /// Builds a heuristic graph node from registration inputs (path and line are 1-based source coords).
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

/// Heuristic relation edge label used by the symbol graph substrate.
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

    /// Default confidence for a heuristic relation kind (calls/implements high; defined-in low).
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

/// Heuristic relation suggestion with source, target, and confidence metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeuristicRelationHint {
    pub source_symbol: SymbolNode,
    pub target_symbol: SymbolNode,
    pub relation: RelationKind,
    pub confidence: HeuristicConfidence,
}

/// SCIP symbol-role bitmask value marking a definition occurrence.
pub const SCIP_SYMBOL_ROLE_DEFINITION: u32 = 0x1;

/// Precise SCIP relationship kind stored in the symbol graph substrate.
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

/// Inclusive source range for a precise SCIP occurrence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PreciseRange {
    pub start_line: usize,
    pub start_column: usize,
    pub end_line: usize,
    pub end_column: usize,
}

impl PreciseRange {
    /// Whether a name can be there. Files are defined as well, at an empty range or over all lines.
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
    /// Whether SCIP roles mark this occurrence as a definition site.
    pub fn is_definition(&self) -> bool {
        (self.symbol_roles & SCIP_SYMBOL_ROLE_DEFINITION) != 0
    }

    /// Whether `line`/`column` fall inside this occurrence range (column optional = any column on line).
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

/// Whether SCIP numbers this symbol per document, so that `local 3` in two files is two symbols.
pub(crate) fn is_local_symbol(symbol: &str) -> bool {
    symbol.starts_with("local ")
}

/// File of a local symbol in navigation data, where `local 3` of a file is `local <file>:local 3`.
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

/// Counts produced by a SCIP ingest or overlay pass into the symbol graph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScipIngestSummary {
    pub artifact_label: String,
    pub documents_ingested: usize,
    pub symbols_upserted: usize,
    pub occurrences_upserted: usize,
    pub relationships_upserted: usize,
}

/// Resource ceilings enforced during SCIP decode and document application.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScipResourceBudgets {
    pub max_payload_bytes: usize,
    pub max_documents: usize,
    pub max_elapsed_ms: u64,
}

impl ScipResourceBudgets {
    /// Disables all SCIP ingest ceilings (payload, documents, elapsed time).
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

/// Failure modes for SCIP ingest bounded by input validation and resource budgets.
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

/// Result alias for SCIP ingest operations bounded by validation and budgets.
pub type ScipIngestResult<T> = Result<T, ScipIngestError>;

/// File format of a SCIP artifact.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScipEncoding {
    /// Frigg's JSON form, which spells the SCIP field names.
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

/// Result alias for symbol graph operations.
pub type SymbolGraphResult<T> = Result<T, SymbolGraphError>;

/// Repository-scoped symbol relation graph that can absorb precise SCIP data while still serving
/// as the shared navigation substrate for heuristic and fallback workflows.
#[derive(Debug, Clone, Default)]
pub struct SymbolGraph {
    heuristic: HeuristicGraph,
    /// SCIP data by repository, in parts that other graphs can share. No symbol and no file is in
    /// more than one part of a repository.
    precise: BTreeMap<String, Vec<Arc<PreciseRepository>>>,
}

impl SymbolGraph {
    /// Starts adding SCIP artifacts to a repository.
    pub fn scip_overlay(&mut self, repository_id: &str) -> ScipOverlay<'_> {
        let parts = self.precise.entry(repository_id.to_owned()).or_default();
        if parts.is_empty() {
            parts.push(Arc::default());
        }
        ScipOverlay::new(Arc::make_mut(&mut parts[0]))
    }

    /// A graph with the SCIP data of others, which it shares with them. No two of them may know the
    /// same file.
    pub(crate) fn sharing_precise_data<'g>(graphs: impl IntoIterator<Item = &'g Self>) -> Self {
        let mut shared = Self::default();
        for (repository_id, parts) in graphs.into_iter().flat_map(|graph| &graph.precise) {
            let all = shared.precise.entry(repository_id.clone()).or_default();
            all.extend(parts.iter().cloned());
        }
        shared
    }

    /// Replaces documents of an index that Frigg makes itself, see
    /// [`PreciseRepository::with_documents_of`]. Both graphs have nothing but one part of the
    /// repository.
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
