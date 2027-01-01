//! MCP runtime tasks, symbol corpora, SCIP snapshots, navigation targets, and tool results.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::mem::{size_of, size_of_val};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::domain::ChannelHealthStatus;
use crate::graph::{PreciseSymbolRecord, ScipEncoding, SymbolGraph};
use crate::indexer::SymbolDefinition;
use crate::languages::{
    BladeSourceEvidence, GooseImport, GooseImports, PhpSourceEvidence, RustExternalModule,
    RustImplementationFact, RustSymbolContext, SymbolLanguage,
};
use crate::mcp::types::{
    ExploreLineWindow, ExploreResponse, FindReferencesResponse, ReadFileResponse, RuntimeTaskKind,
    RuntimeTaskStatus, RuntimeTaskSummary, SearchHybridChannelMetadata,
    SearchHybridChannelWeightsParams, SearchHybridResponse, SearchPatternType,
    SearchSymbolResponse, SearchTextResponse, UndeclaredType,
};
use rmcp::ErrorData;
use rmcp::handler::server::wrapper::Json;
use serde_json::Value;
use tracing::info;

/// Source revision and contiguous symbol range within a repository corpus.
#[derive(Clone, Copy)]
#[cfg_attr(test, derive(Debug, PartialEq))]
pub(crate) struct CorpusSourceFile {
    pub size_bytes: u64,
    pub mtime_ns: Option<u64>,
    /// `None` when no revision could be verified, including an edit during extraction.
    pub hash: Option<blake3::Hash>,
    pub parsed: bool,
    /// Symbol extraction was deferred to an active index run.
    pub left_to_index: bool,
    pub first_symbol: usize,
    pub symbol_count: usize,
}

/// Indexed symbol corpus for one repository, including lookup indexes and language evidence.
#[derive(Clone, Default)]
#[cfg_attr(test, derive(Debug, PartialEq))]
pub(crate) struct RepositorySymbolCorpus {
    pub repository_id: String,
    pub runtime_repository_id: String,
    pub root: PathBuf,
    pub root_signature: String,
    pub source_paths: Vec<PathBuf>,
    pub source_files: Vec<CorpusSourceFile>,
    /// Schemas can explain generated JVM names but have no symbol outline.
    pub has_proto_schema: bool,
    /// Parsed only on demand for Kotlin map accessor recovery.
    pub proto_maps: OnceLock<frigg_scip_jvm::ProtoMaps>,
    /// Files marked `left_to_index` require a partial-results notice and a refresh before reuse.
    pub is_incomplete: bool,
    pub symbols: Vec<SymbolDefinition>,
    pub container_symbol_index_by_index: Vec<Option<usize>>,
    pub symbols_by_relative_path: BTreeMap<String, Vec<usize>>,
    /// Positions of all symbols, ordered by stable id and position.
    pub positions_by_stable_id: Vec<usize>,
    /// Positions of all symbols, ordered by name without regard to case, then by position.
    pub positions_by_name: Vec<usize>,
    /// Full name of each symbol, such as `App\\Report::send`, where its language has one.
    pub canonical_symbol_names: Vec<Option<Box<str>>>,
    /// PHP symbols sorted by case-insensitive full name, then stable id. Blood and Goose
    /// lookups start from the short name instead.
    pub positions_by_canonical_name: Vec<usize>,
    pub rust_symbol_context_by_index: Vec<Option<RustSymbolContext>>,
    pub rust_external_modules: Vec<RustExternalModule>,
    pub rust_implementation_facts: Vec<RustImplementationFact>,
    pub php_evidence_by_relative_path: BTreeMap<String, PhpSourceEvidence>,
    pub blade_evidence_by_relative_path: BTreeMap<String, BladeSourceEvidence>,
    pub goose_imports: GooseImports,
    /// Display-only headers after the name, keyed by Goose function position.
    pub goose_signature_suffixes: BTreeMap<usize, Box<str>>,
    /// Lazy PHP and Blade relation graph, independent of the repository's SCIP indexes.
    pub relations: OnceLock<SymbolGraph>,
    pub diagnostics: RepositoryDiagnosticsSummary,
}

impl RepositorySymbolCorpus {
    /// Heap estimate used when enforcing the symbol corpus cache budget.
    pub(crate) fn estimated_heap_bytes(&self) -> usize {
        size_of::<Self>()
            + self.repository_id.len()
            + self.runtime_repository_id.len()
            + path_bytes(&self.root)
            + self.root_signature.len()
            + path_vec_bytes(&self.source_paths)
            + size_of_val(self.source_files.as_slice())
            + symbol_vec_bytes(&self.symbols)
            + self.container_symbol_index_by_index.capacity() * size_of::<Option<usize>>()
            + string_vec_map_bytes(&self.symbols_by_relative_path)
            + size_of_val(self.positions_by_stable_id.as_slice())
            + size_of_val(self.positions_by_name.as_slice())
            + size_of_val(self.canonical_symbol_names.as_slice())
            + self
                .canonical_symbol_names
                .iter()
                .flatten()
                .map(|name| name.len())
                .sum::<usize>()
            + size_of_val(self.positions_by_canonical_name.as_slice())
            + self.rust_symbol_context_by_index.capacity() * size_of::<Option<RustSymbolContext>>()
            + self.rust_external_modules.capacity() * size_of::<RustExternalModule>()
            + self
                .rust_external_modules
                .iter()
                .filter_map(|m| m.path_attribute.as_deref())
                .map(str::len)
                .sum::<usize>()
            + rust_implementation_fact_vec_bytes(&self.rust_implementation_facts)
            + php_evidence_map_bytes(&self.php_evidence_by_relative_path)
            + blade_evidence_map_bytes(&self.blade_evidence_by_relative_path)
            + goose_imports_bytes(&self.goose_imports)
            + self.goose_signature_suffixes.len() * map_slot_bytes::<usize, Box<str>>()
            + self
                .goose_signature_suffixes
                .values()
                .map(|s| s.len())
                .sum::<usize>()
    }
}

/// Heap bytes one map entry takes in B-tree nodes, which are about two thirds full on average.
const fn map_slot_bytes<K, V>() -> usize {
    size_of::<(K, V)>() * 3 / 2
}

fn path_bytes(path: &Path) -> usize {
    size_of::<PathBuf>() + path.as_os_str().to_string_lossy().len()
}

fn path_vec_bytes(paths: &[PathBuf]) -> usize {
    size_of_val(paths) + paths.iter().map(|path| path_bytes(path)).sum::<usize>()
}

pub(crate) fn symbol_vec_bytes(symbols: &[SymbolDefinition]) -> usize {
    size_of_val(symbols)
        + symbols
            .iter()
            .map(|symbol| symbol.name.len())
            .sum::<usize>()
        + symbols
            .chunk_by(|left, right| Arc::ptr_eq(&left.path, &right.path))
            .map(|file| file[0].path.as_os_str().len())
            .sum::<usize>()
}

pub(crate) fn string_vec_map_bytes(map: &BTreeMap<String, Vec<usize>>) -> usize {
    map.len() * map_slot_bytes::<String, Vec<usize>>()
        + map
            .iter()
            .map(|(key, values)| key.len() + values.capacity() * size_of::<usize>())
            .sum::<usize>()
}

fn optional_string_bytes(value: &Option<String>) -> usize {
    value.as_ref().map(|value| value.len()).unwrap_or_default()
}

fn rust_implementation_fact_vec_bytes(facts: &[RustImplementationFact]) -> usize {
    size_of_val(facts)
        + facts
            .iter()
            .map(|fact| optional_string_bytes(&fact.trait_name) + fact.self_type.len())
            .sum::<usize>()
}

fn php_evidence_map_bytes(map: &BTreeMap<String, PhpSourceEvidence>) -> usize {
    map.len() * map_slot_bytes::<String, PhpSourceEvidence>()
        + map
            .iter()
            .map(|(path, evidence)| path.len() + php_evidence_bytes(evidence))
            .sum::<usize>()
}

fn goose_imports_bytes(imports: &GooseImports) -> usize {
    imports.by_file.len() * map_slot_bytes::<PathBuf, Vec<GooseImport>>()
        + imports
            .leads_to
            .iter()
            .map(|files| size_of::<Vec<usize>>() + size_of_val(files.as_slice()))
            .sum::<usize>()
        + imports
            .by_file
            .iter()
            .map(|(path, imports)| {
                let files = imports.iter().map(|import| import.file.len());
                path_bytes(path) + size_of_val(imports.as_slice()) + files.sum::<usize>()
            })
            .sum::<usize>()
}

fn php_evidence_bytes(evidence: &PhpSourceEvidence) -> usize {
    evidence.declaration_relations.capacity()
        * size_of::<crate::languages::PhpDeclarationRelation>()
        + evidence
            .declaration_relations
            .iter()
            .map(|item| item.source_name.len() + item.target_name.len())
            .sum::<usize>()
        + evidence.target_evidence.capacity() * size_of::<crate::languages::PhpTargetEvidence>()
        + evidence
            .target_evidence
            .iter()
            .map(|item| {
                item.target_canonical_name.len() + optional_string_bytes(&item.target_member_name)
            })
            .sum::<usize>()
}

fn blade_evidence_map_bytes(map: &BTreeMap<String, BladeSourceEvidence>) -> usize {
    map.len() * map_slot_bytes::<String, BladeSourceEvidence>()
        + map
            .iter()
            .map(|(path, evidence)| path.len() + blade_evidence_bytes(evidence))
            .sum::<usize>()
}

fn blade_evidence_bytes(evidence: &BladeSourceEvidence) -> usize {
    evidence.relations.capacity() * size_of::<crate::languages::BladeRelationEvidence>()
        + size_of_val(&*evidence.component_ends)
        + evidence
            .relations
            .iter()
            .map(|item| item.target_name.len())
            .sum::<usize>()
}

/// Aggregate diagnostic counts collected while building one repository symbol corpus.
#[derive(Debug, Clone, Default)]
#[cfg_attr(test, derive(PartialEq))]
pub(crate) struct RepositoryDiagnosticsSummary {
    pub manifest_walk_count: usize,
    pub manifest_read_count: usize,
    pub symbol_extraction_count: usize,
}

/// Ranked symbol candidate considered during navigation target resolution.
#[derive(Clone)]
pub(crate) struct SymbolCandidate {
    pub rank: u8,
    pub path_class: &'static str,
    pub repository_id: String,
    pub root: PathBuf,
    /// Stable outline id, or the SCIP symbol string for a definition absent from the outline.
    pub id: String,
    /// The index may distinguish more symbol kinds than the outline.
    pub kind: String,
    pub symbol: SymbolDefinition,
}

/// Selected candidate and its corpus snapshot. Selection alone does not imply a precise match.
#[derive(Clone)]
pub(crate) struct ResolvedSymbolTarget {
    pub candidate: SymbolCandidate,
    pub corpus: Arc<RepositorySymbolCorpus>,
    pub candidate_count: usize,
    pub selected_rank_candidate_count: usize,
    /// For name-only queries, one example path per other language declaring the same name.
    pub namesakes: Vec<String>,
    /// SCIP identity established during target resolution, if any.
    pub precise_symbol: Option<PreciseSymbolRecord>,
}

/// Ambiguous navigation target requiring caller disambiguation.
#[derive(Clone)]
pub(crate) struct DisambiguationRequiredSymbolTarget {
    pub candidates: Vec<SymbolCandidate>,
    pub candidate_count: usize,
    pub selected_rank_candidate_count: usize,
}

/// SCIP identity and graph for navigation that does not require a matching outline entry.
#[derive(Clone)]
pub(crate) struct DirectPreciseNavigationTarget {
    pub repository_id: String,
    pub root: PathBuf,
    pub precise_target: PreciseSymbolRecord,
    pub coverage_mode: PreciseCoverageMode,
    pub ingest_stats: PreciseIngestStats,
    pub graph: Arc<SymbolGraph>,
    pub source_files_discovered: usize,
}

/// Result of resolving one navigation symbol query to a target or candidate set.
#[derive(Clone)]
pub(crate) enum NavigationTargetSelection {
    Resolved(Box<ResolvedSymbolTarget>),
    DisambiguationRequired(DisambiguationRequiredSymbolTarget),
    /// The compiler supplies a local binding without a declaration span or reference identity.
    ImplicitParameter {
        is_sure: bool,
    },
    /// Only a confirmed external target can rule out a local namesake.
    Outside {
        is_sure: bool,
        /// Available when precise occurrences agree on one symbol.
        uses: Option<Box<DirectPreciseNavigationTarget>>,
    },
    /// No matching symbol. For `Self`, the payload can identify an undeclared type.
    Unresolved(Option<Box<UndeclaredType>>),
}

/// Target selection and the evidence shared by navigation tools and impact sections.
#[derive(Clone)]
pub(crate) struct ResolvedNavigationTarget {
    pub symbol_query: String,
    pub selection: NavigationTargetSelection,
    pub resolution_source: &'static str,
    /// Keep the graph used for resolution even if a new index finishes before the response.
    pub precise_graph: Option<CachedPreciseGraph>,
}

/// Result bundle for `read_file`, including best-effort provenance attribution.
pub(crate) struct ReadFileExecution {
    pub result: Result<ReadFileResponse, ErrorData>,
    pub provenance_result: Result<(), ErrorData>,
}

/// Execution summary for `search_text` used to emit diagnostics and tool-call telemetry.
#[allow(dead_code)]
pub(crate) struct SearchTextExecution {
    pub result: Result<Json<SearchTextResponse>, ErrorData>,
    pub provenance_result: Result<(), ErrorData>,
    pub scoped_repository_ids: Vec<String>,
    pub total_matches: usize,
    pub effective_limit: Option<usize>,
    pub effective_pattern_type: Option<SearchPatternType>,
    pub diagnostics_count: usize,
    pub walk_diagnostics_count: usize,
    pub read_diagnostics_count: usize,
}

/// Execution summary for `explore`, including resolved scope and pagination metadata.
pub(crate) struct ExploreExecution {
    pub result: Result<ExploreResponse, ErrorData>,
    pub resolved_repository_id: Option<String>,
    pub resolved_path: Option<String>,
    pub resolved_absolute_path: Option<String>,
    pub effective_context_lines: Option<usize>,
    pub effective_max_matches: Option<usize>,
    pub scan_scope: Option<ExploreLineWindow>,
    pub total_matches: usize,
    pub truncated: bool,
}

/// Execution summary for `search_hybrid`, including channel health and optional result anchors.
#[allow(dead_code)]
pub(crate) struct SearchHybridExecution {
    pub result: Result<Json<SearchHybridResponse>, ErrorData>,
    pub provenance_result: Result<(), ErrorData>,
    pub scoped_repository_ids: Vec<String>,
    pub effective_limit: Option<usize>,
    pub effective_weights: Option<SearchHybridChannelWeightsParams>,
    pub diagnostics_count: usize,
    pub walk_diagnostics_count: usize,
    pub read_diagnostics_count: usize,
    pub semantic_requested: Option<bool>,
    pub semantic_enabled: Option<bool>,
    pub semantic_status: Option<ChannelHealthStatus>,
    pub semantic_reason: Option<String>,
    pub semantic_candidate_count: Option<usize>,
    pub semantic_hit_count: Option<usize>,
    pub semantic_match_count: Option<usize>,
    pub warning: Option<String>,
    pub channel_metadata: Option<BTreeMap<String, SearchHybridChannelMetadata>>,
    pub match_anchors: Option<Value>,
}

const RUNTIME_TASK_RECENT_LIMIT: usize = 16;
/// Phase of a precise generation that has not found an installed tool yet.
pub const PRECISE_TOOL_LOOKUP_PHASE: &str = "precise_tool_lookup";

/// Coordinates active repository tasks and retains a bounded history for status reports.
#[derive(Debug, Default)]
pub struct RuntimeTaskRegistry {
    next_sequence: u64,
    active: BTreeMap<String, RuntimeTaskSummary>,
    recent: VecDeque<RuntimeTaskSummary>,
}

impl RuntimeTaskRegistry {
    /// Creates an empty runtime task registry with no active or recent work.
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a task without checking for conflicts. Its id is local to this registry.
    pub fn start_task(
        &mut self,
        kind: RuntimeTaskKind,
        repository_id: impl Into<String>,
        phase: impl Into<String>,
        detail: Option<String>,
    ) -> String {
        self.next_sequence = self.next_sequence.saturating_add(1);
        let repository_id = repository_id.into();
        let phase = phase.into();
        let task_id = format!(
            "{}:{}:{:04}",
            runtime_task_kind_name(kind),
            repository_id,
            self.next_sequence
        );
        let summary = RuntimeTaskSummary {
            task_id: task_id.clone(),
            kind,
            status: RuntimeTaskStatus::Running,
            repository_id,
            phase,
            created_at_ms: now_unix_ms(),
            finished_at_ms: None,
            detail,
        };
        info!(
            task_id = %summary.task_id,
            task_kind = runtime_task_kind_name(summary.kind),
            repository_id = %summary.repository_id,
            phase = %summary.phase,
            detail = summary.detail.as_deref().unwrap_or(""),
            "runtime task started"
        );
        self.active.insert(task_id.clone(), summary);
        task_id
    }

    /// Starts a task only when none of the supplied repository aliases already has conflicting work.
    pub fn start_task_if_no_active_for_any_repository(
        &mut self,
        conflict_kinds: &[RuntimeTaskKind],
        repository_ids: &[&str],
        kind: RuntimeTaskKind,
        repository_id: impl Into<String>,
        phase: impl Into<String>,
        detail: Option<String>,
    ) -> Result<String, Vec<RuntimeTaskSummary>> {
        let active_tasks =
            self.active_tasks_for_kinds_and_any_repository(conflict_kinds, repository_ids);
        if !active_tasks.is_empty() {
            return Err(active_tasks);
        }
        Ok(self.start_task(kind, repository_id, phase, detail))
    }

    /// Moves an active task into the bounded recent-task history with its final status.
    pub fn finish_task(
        &mut self,
        task_id: &str,
        status: RuntimeTaskStatus,
        detail: Option<String>,
    ) {
        let Some(mut summary) = self.active.remove(task_id) else {
            return;
        };
        summary.status = status;
        summary.finished_at_ms = Some(now_unix_ms());
        if detail.is_some() {
            summary.detail = detail;
        }
        let duration_ms = summary
            .finished_at_ms
            .unwrap_or(summary.created_at_ms)
            .saturating_sub(summary.created_at_ms);
        info!(
            task_id = %summary.task_id,
            task_kind = runtime_task_kind_name(summary.kind),
            repository_id = %summary.repository_id,
            phase = %summary.phase,
            status = runtime_task_status_name(summary.status),
            duration_ms,
            detail = summary.detail.as_deref().unwrap_or(""),
            "runtime task finished"
        );
        self.push_recent(summary);
    }

    /// Lists active tasks oldest first, breaking timestamp ties by task id.
    pub fn active_tasks(&self) -> Vec<RuntimeTaskSummary> {
        let mut tasks = self.active.values().cloned().collect::<Vec<_>>();
        tasks.sort_by(|left, right| {
            left.created_at_ms
                .cmp(&right.created_at_ms)
                .then(left.task_id.cmp(&right.task_id))
        });
        tasks
    }

    /// Checks for exact task-kind, repository-id, and phase activity.
    pub fn has_active_task(&self, kind: RuntimeTaskKind, repository_id: &str, phase: &str) -> bool {
        self.active.values().any(|task| {
            task.kind == kind && task.repository_id == repository_id && task.phase == phase
        })
    }

    /// Checks whether one repository already has active work of the requested kind.
    pub fn has_active_task_for_repository(
        &self,
        kind: RuntimeTaskKind,
        repository_id: &str,
    ) -> bool {
        self.active
            .values()
            .any(|task| task.kind == kind && task.repository_id == repository_id)
    }

    /// Matches the supplied ids literally; the registry does not resolve storage aliases.
    pub fn has_active_task_for_any_repository(
        &self,
        kind: RuntimeTaskKind,
        repository_ids: &[&str],
    ) -> bool {
        self.active
            .values()
            .any(|task| task.kind == kind && repository_ids.contains(&task.repository_id.as_str()))
    }

    /// Returns conflicting active tasks for a set of kinds and repository aliases.
    pub fn active_tasks_for_kinds_and_any_repository(
        &self,
        kinds: &[RuntimeTaskKind],
        repository_ids: &[&str],
    ) -> Vec<RuntimeTaskSummary> {
        let mut tasks = self
            .active
            .values()
            .filter(|task| {
                kinds.contains(&task.kind) && repository_ids.contains(&task.repository_id.as_str())
            })
            .cloned()
            .collect::<Vec<_>>();
        tasks.sort_by(|left, right| {
            left.created_at_ms
                .cmp(&right.created_at_ms)
                .then(left.task_id.cmp(&right.task_id))
        });
        tasks
    }

    /// Returns recently completed tasks newest-first for runtime status payloads.
    pub fn recent_tasks(&self) -> Vec<RuntimeTaskSummary> {
        self.recent.iter().rev().cloned().collect::<Vec<_>>()
    }

    /// Moves the active tasks of one kind and repository to their next phase.
    pub fn set_active_phase(&mut self, kind: RuntimeTaskKind, repository_id: &str, phase: &str) {
        for task in self.active.values_mut() {
            if task.kind == kind && task.repository_id == repository_id {
                task.phase = phase.to_owned();
            }
        }
    }

    /// Updates task detail in active or recent history when late error context becomes available.
    pub fn update_task_detail(&mut self, task_id: &str, detail: Option<String>) -> bool {
        if let Some(task) = self.active.get_mut(task_id) {
            task.detail = detail;
            return true;
        }
        if let Some(task) = self.recent.iter_mut().find(|task| task.task_id == task_id) {
            task.detail = detail;
            return true;
        }
        false
    }

    fn push_recent(&mut self, summary: RuntimeTaskSummary) {
        self.recent.push_back(summary);
        while self.recent.len() > RUNTIME_TASK_RECENT_LIMIT {
            self.recent.pop_front();
        }
    }
}

/// Marks unfinished work failed on drop, including cancellation and unwinding.
pub struct RuntimeTaskGuard {
    registry: Arc<RwLock<RuntimeTaskRegistry>>,
    task_id: Option<String>,
}

impl RuntimeTaskGuard {
    /// Starts a registry task and ensures unfinished work is marked failed when the guard drops.
    pub fn start(
        registry: Arc<RwLock<RuntimeTaskRegistry>>,
        kind: RuntimeTaskKind,
        repository_id: impl Into<String>,
        phase: impl Into<String>,
        detail: Option<String>,
    ) -> Self {
        let task_id = registry
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .start_task(kind, repository_id, phase, detail);
        Self {
            registry,
            task_id: Some(task_id),
        }
    }

    /// Checks the supplied repository aliases and registers the task under one write lock.
    /// Returns the conflicting tasks without registering new work if any are active.
    pub fn try_start_if_no_active_for_any_repository(
        registry: Arc<RwLock<RuntimeTaskRegistry>>,
        conflict_kinds: &[RuntimeTaskKind],
        repository_ids: &[&str],
        kind: RuntimeTaskKind,
        repository_id: impl Into<String>,
        phase: impl Into<String>,
        detail: Option<String>,
    ) -> Result<Self, Vec<RuntimeTaskSummary>> {
        let task_id = registry
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .start_task_if_no_active_for_any_repository(
                conflict_kinds,
                repository_ids,
                kind,
                repository_id,
                phase,
                detail,
            )?;
        Ok(Self {
            registry,
            task_id: Some(task_id),
        })
    }

    /// Returns the active task id. Panics after [`Self::finish`].
    pub fn task_id(&self) -> &str {
        self.task_id
            .as_deref()
            .expect("runtime task guard should hold an active task id")
    }

    /// Finishes the current task and starts its successor under one registry write lock.
    /// If the next kind is already active, the current task still succeeds but no new guard
    /// is returned. A missing current task also returns `None`.
    pub fn succeed_and_continue_as(
        mut self,
        kind: RuntimeTaskKind,
        phase: impl Into<String>,
    ) -> Option<Self> {
        let task_id = self.task_id.take()?;
        let mut registry = self
            .registry
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let repository_id = registry.active.get(&task_id)?.repository_id.clone();
        registry.finish_task(&task_id, RuntimeTaskStatus::Succeeded, None);
        let next = registry.start_task_if_no_active_for_any_repository(
            &[kind],
            &[repository_id.as_str()],
            kind,
            repository_id.as_str(),
            phase,
            None,
        );
        drop(registry);
        self.task_id = Some(next.ok()?);
        Some(self)
    }

    /// Completes the guarded task exactly once and removes the drop-time failure fallback.
    pub fn finish(&mut self, status: RuntimeTaskStatus, detail: Option<String>) {
        self.finish_inner(status, detail);
    }

    fn finish_inner(&mut self, status: RuntimeTaskStatus, detail: Option<String>) {
        let Some(task_id) = self.task_id.take() else {
            return;
        };
        self.registry
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .finish_task(&task_id, status, detail);
    }
}

impl Drop for RuntimeTaskGuard {
    fn drop(&mut self) {
        if self.task_id.is_some() {
            self.finish_inner(
                RuntimeTaskStatus::Failed,
                Some("runtime task owner dropped before reporting completion".to_owned()),
            );
        }
    }
}

fn runtime_task_kind_name(kind: RuntimeTaskKind) -> &'static str {
    match kind {
        RuntimeTaskKind::ChangedIndex => "changed_index",
        RuntimeTaskKind::SemanticRefresh => "semantic_refresh",
        RuntimeTaskKind::PrecisePrewarm => "precise_prewarm",
        RuntimeTaskKind::PreciseGenerate => "precise_generate",
        RuntimeTaskKind::WorkspacePrepare => "workspace_prepare",
        RuntimeTaskKind::WorkspaceIndex => "workspace_index",
    }
}

fn runtime_task_status_name(status: RuntimeTaskStatus) -> &'static str {
    match status {
        RuntimeTaskStatus::Running => "running",
        RuntimeTaskStatus::Succeeded => "succeeded",
        RuntimeTaskStatus::Failed => "failed",
    }
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

/// Execution summary for `search_symbol`, including corpus diagnostics and effective limit.
pub(crate) struct SearchSymbolExecution {
    pub result: Result<Json<SearchSymbolResponse>, ErrorData>,
    pub scoped_repository_ids: Vec<String>,
    pub diagnostics_count: usize,
    pub manifest_walk_diagnostics_count: usize,
    pub manifest_read_diagnostics_count: usize,
    pub symbol_extraction_diagnostics_count: usize,
    pub effective_limit: Option<usize>,
}

/// Borrows a ranked candidate so only symbols on the requested page need an owned `SymbolMatch`.
pub(crate) struct RankedSymbolMatch<'a> {
    pub rank: u8,
    pub path_class_rank: u8,
    pub context_rank: u8,
    pub corpus: &'a RepositorySymbolCorpus,
    pub symbol_index: usize,
    pub path: Arc<str>,
    pub path_class: &'static str,
}

/// Request-local path classifications keyed by shared corpus path pointers.
#[derive(Default)]
pub(crate) struct RankedFiles(HashMap<*const Path, (Arc<str>, &'static str)>);

impl RankedFiles {
    /// Each matching name registers its file before path or test-context filtering.
    pub(crate) fn has_candidates(&self) -> bool {
        !self.0.is_empty()
    }

    /// The corpus must keep each path allocation alive while its pointer is a cache key.
    pub(crate) fn get_or_read(
        &mut self,
        path: &Arc<Path>,
        read: impl FnOnce() -> (Arc<str>, &'static str),
    ) -> (Arc<str>, &'static str) {
        let file = self.0.entry(Arc::as_ptr(path)).or_insert_with(read);
        (Arc::clone(&file.0), file.1)
    }
}

impl RankedSymbolMatch<'_> {
    pub(crate) fn symbol(&self) -> &SymbolDefinition {
        &self.corpus.symbols[self.symbol_index]
    }

    /// Compare columns last so same-line overloads stay distinct without reordering other names.
    pub(crate) fn row_key(&self) -> (&str, &str, usize, &'static str, &str, usize) {
        let symbol = self.symbol();
        (
            &self.corpus.repository_id,
            &self.path,
            symbol.line,
            symbol.kind.as_str(),
            &symbol.name,
            symbol.span.start_column,
        )
    }
}

/// Execution summary for `find_references`, including precise and source fallback budgets.
#[allow(dead_code)]
pub(crate) struct FindReferencesExecution {
    pub result: Result<Json<FindReferencesResponse>, ErrorData>,
    pub provenance_result: Result<(), ErrorData>,
    pub scoped_repository_ids: Vec<String>,
    pub total_matches: usize,
    pub selected_symbol_id: Option<String>,
    pub selected_precise_symbol: Option<String>,
    pub resolution_precision: Option<String>,
    pub resolution_source: Option<String>,
    pub diagnostics_count: usize,
    pub manifest_walk_diagnostics_count: usize,
    pub manifest_read_diagnostics_count: usize,
    pub symbol_extraction_diagnostics_count: usize,
    pub source_read_diagnostics_count: usize,
    pub precise_artifacts_discovered: usize,
    pub precise_artifacts_discovered_bytes: u64,
    pub precise_artifacts_ingested: usize,
    pub precise_artifacts_ingested_bytes: u64,
    pub precise_artifacts_failed: usize,
    pub precise_artifacts_failed_bytes: u64,
    pub precise_reference_count: usize,
    pub source_files_discovered: usize,
    pub source_files_loaded: usize,
    pub source_bytes_loaded: u64,
    pub effective_limit: Option<usize>,
}

/// One failed precise-artifact candidate retained for user-facing ingest diagnostics.
#[derive(Debug, Clone)]
pub(crate) struct PreciseArtifactFailureSample {
    pub artifact_label: String,
    pub stage: String,
    pub detail: String,
}

/// Precise-artifact discovery and ingest counters collected during graph build.
#[derive(Debug, Clone, Default)]
pub(crate) struct PreciseIngestStats {
    pub candidate_directories: Vec<String>,
    pub discovered_artifacts: Vec<String>,
    pub artifacts_discovered: usize,
    pub artifacts_discovered_bytes: u64,
    pub artifacts_ingested: usize,
    pub artifacts_ingested_bytes: u64,
    pub artifacts_failed: usize,
    pub artifacts_failed_bytes: u64,
    pub failed_artifacts: Vec<PreciseArtifactFailureSample>,
    /// [`RESOLVERS`](crate::languages::RESOLVERS) with pending indexes absent from this graph.
    pub being_written: Vec<&'static str>,
}

impl PreciseIngestStats {
    /// Merges artifact diagnostics, leaving pending resolver names unchanged.
    pub(crate) fn add(&mut self, other: &Self) {
        self.candidate_directories
            .extend_from_slice(&other.candidate_directories);
        self.discovered_artifacts
            .extend_from_slice(&other.discovered_artifacts);
        self.artifacts_discovered += other.artifacts_discovered;
        self.artifacts_discovered_bytes += other.artifacts_discovered_bytes;
        self.artifacts_ingested += other.artifacts_ingested;
        self.artifacts_ingested_bytes += other.artifacts_ingested_bytes;
        self.artifacts_failed += other.artifacts_failed;
        self.artifacts_failed_bytes += other.artifacts_failed_bytes;
        self.failed_artifacts
            .extend_from_slice(&other.failed_artifacts);
    }
}

/// Resource ceilings that keep reference search bounded across SCIP artifacts and source fallback.
#[derive(Debug, Clone, Copy)]
pub(crate) struct FindReferencesResourceBudgets {
    pub scip_max_artifacts: usize,
    pub scip_max_artifact_bytes: usize,
    pub scip_max_total_bytes: usize,
    pub scip_max_documents_per_artifact: usize,
    pub scip_max_elapsed_ms: u64,
    pub source_max_files: usize,
    pub source_max_file_bytes: usize,
    pub source_max_total_bytes: usize,
    pub source_max_elapsed_ms: u64,
}

/// Repository graph assembled from independently refreshed external and built-in SCIP parts.
#[derive(Debug, Clone)]
pub(crate) struct CachedPreciseGraph {
    /// Combined graph of the current parts only.
    pub graph: Arc<SymbolGraph>,
    pub ingest_stats: PreciseIngestStats,
    pub discovery: ScipArtifactDiscovery,
    pub coverage_mode: PreciseCoverageMode,
    pub parts: Vec<Arc<LoadedScipFiles>>,
    /// Superseded parts available for incremental rebuilds, never for serving queries.
    pub outdated: Vec<Arc<LoadedScipFiles>>,
}

/// Independently reloadable SCIP group: `.frigg/scip` or one built-in resolver's index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ScipFileSet {
    /// Built-in resolver name, absent for external artifacts.
    pub resolver: Option<&'static str>,
    pub discovery: ScipArtifactDiscovery,
    /// Size and modification time of the precise config, which can exclude SCIP files.
    pub config_digest: Option<(u64, Option<u64>)>,
}

/// Parsed graph and coverage evidence for one SCIP group.
#[derive(Debug, Clone)]
pub(crate) struct LoadedScipFiles {
    pub files: ScipFileSet,
    pub graph: SymbolGraph,
    pub languages: BTreeSet<SymbolLanguage>,
    pub ingest_stats: PreciseIngestStats,
    /// Per-path document hashes for built-in indexes.
    pub document_hashes: HashMap<String, String>,
}

/// How completely precise artifacts cover navigation for one repository.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PreciseCoverageMode {
    Full,
    Partial,
    None,
}

impl PreciseCoverageMode {
    /// Wire-stable coverage label (`full` / `partial` / `none`).
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::Partial => "partial",
            Self::None => "none",
        }
    }
}

/// Stable file metadata digest for a discovered SCIP artifact candidate.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct ScipArtifactDigest {
    pub path: PathBuf,
    pub format: ScipArtifactFormat,
    pub size_bytes: u64,
    pub mtime_ns: Option<u64>,
}

/// SCIP files found for precise ingest, and the directories that were searched.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ScipArtifactDiscovery {
    pub candidate_directories: Vec<String>,
    pub artifact_digests: Vec<ScipArtifactDigest>,
}

/// On-disk encoding supported for SCIP precise-artifact ingest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum ScipArtifactFormat {
    Json,
    Protobuf,
}

impl ScipArtifactFormat {
    /// Infers encoding from extension (`.json` or `.scip`); unknown extensions yield `None`.
    pub(crate) fn from_path(path: &Path) -> Option<Self> {
        match path.extension().and_then(|ext| ext.to_str()) {
            Some("json") => Some(Self::Json),
            Some("scip") => Some(Self::Protobuf),
            _ => None,
        }
    }

    pub(crate) fn encoding(self) -> ScipEncoding {
        match self {
            Self::Json => ScipEncoding::Json,
            Self::Protobuf => ScipEncoding::Protobuf,
        }
    }

    /// Wire-stable format label for discovery digests.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Json => "json",
            Self::Protobuf => "protobuf",
        }
    }
}

/// FNV-1a cache signatures with a fixed seed and field encoding across processes.
#[derive(Debug, Clone, Copy)]
pub(crate) struct DeterministicSignatureHasher {
    state: u64,
}

impl DeterministicSignatureHasher {
    const OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
    const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

    pub(crate) fn new() -> Self {
        Self {
            state: Self::OFFSET_BASIS,
        }
    }

    pub(crate) fn write_bytes(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.state ^= u64::from(*byte);
            self.state = self.state.wrapping_mul(Self::FNV_PRIME);
        }
    }

    /// Separates fields with a byte that cannot occur in a UTF-8 string.
    pub(crate) fn write_separator(&mut self) {
        self.write_bytes(&[0xff]);
    }

    pub(crate) fn write_str(&mut self, value: &str) {
        self.write_bytes(value.as_bytes());
        self.write_separator();
    }

    /// Writes a little-endian u64 followed by the field separator.
    pub(crate) fn write_u64(&mut self, value: u64) {
        self.write_bytes(&value.to_le_bytes());
        self.write_separator();
    }

    /// Tagged optional u64 so `None` and `Some(0)` remain distinct.
    pub(crate) fn write_optional_u64(&mut self, value: Option<u64>) {
        match value {
            Some(value) => {
                self.write_bytes(&[1]);
                self.write_u64(value);
            }
            None => {
                self.write_bytes(&[0]);
                self.write_separator();
            }
        }
    }

    /// Final 16-character lowercase hex digest of the running state.
    pub(crate) fn finish_hex(self) -> String {
        format!("{:016x}", self.state)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runtime_task_registry_tracks_active_and_recent_tasks() {
        let mut registry = RuntimeTaskRegistry::new();
        let first = registry.start_task(
            RuntimeTaskKind::ChangedIndex,
            "repo-001",
            "changed_only_index",
            Some("watch root /tmp/repo-001".to_owned()),
        );
        let second = registry.start_task(
            RuntimeTaskKind::SemanticRefresh,
            "repo-001",
            "semantic_attach_refresh",
            None,
        );

        let active = registry.active_tasks();
        assert_eq!(active.len(), 2);
        assert_eq!(active[0].task_id, first);
        assert_eq!(active[1].task_id, second);

        registry.finish_task(
            &first,
            RuntimeTaskStatus::Succeeded,
            Some("index complete".to_owned()),
        );
        registry.finish_task(
            &second,
            RuntimeTaskStatus::Failed,
            Some("startup validation failed".to_owned()),
        );

        assert!(registry.active_tasks().is_empty());
        let recent = registry.recent_tasks();
        assert_eq!(recent.len(), 2);
        assert_eq!(recent[0].task_id, second);
        assert_eq!(recent[0].status, RuntimeTaskStatus::Failed);
        assert_eq!(recent[1].task_id, first);
        assert_eq!(recent[1].status, RuntimeTaskStatus::Succeeded);
    }

    #[test]
    fn has_active_task_for_any_repository_treats_stable_and_runtime_ids_as_aliases() {
        let mut registry = RuntimeTaskRegistry::new();
        let task = registry.start_task(
            RuntimeTaskKind::SemanticRefresh,
            "repo-001",
            "watch_semantic_followup",
            None,
        );

        assert!(registry.has_active_task_for_any_repository(
            RuntimeTaskKind::SemanticRefresh,
            &["myrepo-abc123def456", "repo-001"],
        ));
        assert!(!registry.has_active_task_for_repository(
            RuntimeTaskKind::SemanticRefresh,
            "myrepo-abc123def456",
        ));
        assert!(!registry.has_active_task_for_any_repository(
            RuntimeTaskKind::WorkspaceIndex,
            &["myrepo-abc123def456", "repo-001"],
        ));

        registry.finish_task(&task, RuntimeTaskStatus::Succeeded, None);
        assert!(!registry.has_active_task_for_any_repository(
            RuntimeTaskKind::SemanticRefresh,
            &["myrepo-abc123def456", "repo-001"],
        ));
    }

    #[test]
    fn runtime_task_registry_atomic_start_rejects_conflicting_alias_without_insert() {
        let mut registry = RuntimeTaskRegistry::new();
        let active = registry.start_task(
            RuntimeTaskKind::WorkspaceIndex,
            "stable-repo",
            "workspace_index",
            None,
        );

        let rejected = registry
            .start_task_if_no_active_for_any_repository(
                &[
                    RuntimeTaskKind::WorkspaceIndex,
                    RuntimeTaskKind::ChangedIndex,
                ],
                &["repo-001", "stable-repo"],
                RuntimeTaskKind::ChangedIndex,
                "repo-001",
                "watch_manifest_fast",
                None,
            )
            .expect_err("conflicting active alias should reject atomic task start");

        assert_eq!(rejected.len(), 1);
        assert_eq!(rejected[0].task_id, active);
        assert_eq!(registry.active_tasks().len(), 1);

        registry.finish_task(&active, RuntimeTaskStatus::Succeeded, None);
        let started = registry
            .start_task_if_no_active_for_any_repository(
                &[
                    RuntimeTaskKind::WorkspaceIndex,
                    RuntimeTaskKind::ChangedIndex,
                ],
                &["repo-001", "stable-repo"],
                RuntimeTaskKind::ChangedIndex,
                "repo-001",
                "watch_manifest_fast",
                None,
            )
            .expect("task should start once conflicting alias finishes");
        let active_tasks = registry.active_tasks();
        assert_eq!(active_tasks.len(), 1);
        assert_eq!(active_tasks[0].task_id, started);
        assert_eq!(active_tasks[0].repository_id, "repo-001");
    }

    #[test]
    fn runtime_task_guard_finishes_explicit_status_once() {
        let registry = Arc::new(RwLock::new(RuntimeTaskRegistry::new()));
        let mut guard = RuntimeTaskGuard::start(
            Arc::clone(&registry),
            RuntimeTaskKind::WorkspaceIndex,
            "repo-001",
            "workspace_index",
            None,
        );
        let task_id = guard.task_id().to_owned();

        guard.finish(RuntimeTaskStatus::Succeeded, Some("done".to_owned()));

        let registry = registry.read().expect("registry lock should be available");
        assert!(registry.active_tasks().is_empty());
        let recent = registry.recent_tasks();
        assert_eq!(recent.len(), 1);
        assert_eq!(recent[0].task_id, task_id);
        assert_eq!(recent[0].status, RuntimeTaskStatus::Succeeded);
        assert_eq!(recent[0].detail.as_deref(), Some("done"));
    }

    #[test]
    fn runtime_task_guard_drop_marks_task_failed() {
        let registry = Arc::new(RwLock::new(RuntimeTaskRegistry::new()));
        let task_id = {
            let guard = RuntimeTaskGuard::start(
                Arc::clone(&registry),
                RuntimeTaskKind::SemanticRefresh,
                "repo-001",
                "semantic_attach_refresh",
                None,
            );
            guard.task_id().to_owned()
        };

        let registry = registry.read().expect("registry lock should be available");
        assert!(registry.active_tasks().is_empty());
        let recent = registry.recent_tasks();
        assert_eq!(recent.len(), 1);
        assert_eq!(recent[0].task_id, task_id);
        assert_eq!(recent[0].status, RuntimeTaskStatus::Failed);
        assert_eq!(
            recent[0].detail.as_deref(),
            Some("runtime task owner dropped before reporting completion")
        );
    }

    #[test]
    #[allow(clippy::panic)]
    fn runtime_task_guard_drop_marks_task_failed_during_unwind() {
        let registry = Arc::new(RwLock::new(RuntimeTaskRegistry::new()));
        let result = std::panic::catch_unwind({
            let registry = Arc::clone(&registry);
            move || {
                let _guard = RuntimeTaskGuard::start(
                    registry,
                    RuntimeTaskKind::PreciseGenerate,
                    "repo-001",
                    "precise_generation",
                    None,
                );
                std::panic::panic_any("simulate runtime task panic");
            }
        });

        assert!(result.is_err());
        let registry = registry.read().expect("registry lock should be available");
        assert!(registry.active_tasks().is_empty());
        let recent = registry.recent_tasks();
        assert_eq!(recent.len(), 1);
        assert_eq!(recent[0].status, RuntimeTaskStatus::Failed);
        assert_eq!(
            recent[0].detail.as_deref(),
            Some("runtime task owner dropped before reporting completion")
        );
    }

    #[test]
    fn runtime_task_guard_atomic_start_returns_conflicts_or_guard() {
        let registry = Arc::new(RwLock::new(RuntimeTaskRegistry::new()));
        let active = registry
            .write()
            .expect("registry lock should be available")
            .start_task(
                RuntimeTaskKind::WorkspacePrepare,
                "repo-001",
                "workspace_prepare",
                None,
            );

        let rejected = RuntimeTaskGuard::try_start_if_no_active_for_any_repository(
            Arc::clone(&registry),
            &[RuntimeTaskKind::WorkspacePrepare],
            &["repo-001"],
            RuntimeTaskKind::WorkspaceIndex,
            "repo-001",
            "workspace_index",
            None,
        );
        assert!(
            rejected.is_err(),
            "guard start should return active conflicts"
        );
        let rejected = rejected.err().expect("active conflicts should be returned");

        assert_eq!(rejected.len(), 1);
        assert_eq!(rejected[0].task_id, active);
        assert_eq!(
            registry
                .read()
                .expect("registry lock should be available")
                .active_tasks()
                .len(),
            1
        );

        registry
            .write()
            .expect("registry lock should be available")
            .finish_task(&active, RuntimeTaskStatus::Succeeded, None);
        let mut guard = RuntimeTaskGuard::try_start_if_no_active_for_any_repository(
            Arc::clone(&registry),
            &[RuntimeTaskKind::WorkspacePrepare],
            &["repo-001"],
            RuntimeTaskKind::WorkspaceIndex,
            "repo-001",
            "workspace_index",
            None,
        )
        .expect("guard should start when no conflicts remain");
        let task_id = guard.task_id().to_owned();
        guard.finish(RuntimeTaskStatus::Succeeded, None);

        let recent = registry
            .read()
            .expect("registry lock should be available")
            .recent_tasks();
        assert!(recent.iter().any(|task| task.task_id == task_id));
    }

    #[test]
    fn runtime_task_registry_updates_recent_task_detail() {
        let mut registry = RuntimeTaskRegistry::new();
        let task_id = registry.start_task(
            RuntimeTaskKind::PrecisePrewarm,
            "repo-001",
            "precise_attach_prewarm",
            None,
        );
        registry.finish_task(
            &task_id,
            RuntimeTaskStatus::Failed,
            Some("generic".to_owned()),
        );

        assert!(registry.update_task_detail(
            &task_id,
            Some("failed to spawn precise prewarm thread: unavailable".to_owned()),
        ));

        let recent = registry.recent_tasks();
        assert_eq!(
            recent[0].detail.as_deref(),
            Some("failed to spawn precise prewarm thread: unavailable")
        );
    }
}
