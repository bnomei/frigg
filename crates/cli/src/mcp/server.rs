//! MCP server orchestration: tool routing, open repositories per session and for requests without
//! one, runtime caches, and the public tool handlers agents invoke over streamable HTTP or stdio.
//!
//! Hygiene (EXP-split-mega-modules): prefer opportunistic extracts into `server/*` when editing
//! for behavior — not LOC-only splits. Keep tool registration discoverable in this crate;
//! see `docs/operator-runbook.md` § Contributor hygiene.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::{
    Arc, Mutex, OnceLock, RwLock, Weak,
    atomic::{AtomicBool, AtomicU64, Ordering},
};
use std::task::Poll;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::domain::model::{GeneratedStructuralFollowUp, ReferenceMatch, SymbolMatch};
use crate::domain::{
    ChannelResult, EvidenceChannel, FriggError, FriggResult, WorkloadPrecisionMode,
};
use crate::graph::scip::ScipSymbolKind;
use crate::graph::{
    PreciseRelationshipKind, RelationKind, ScipIngestError, ScipResourceBudgets, SymbolGraph,
};
use crate::indexer::{
    FileMetadataDigest, HeuristicReference, HeuristicReferenceConfidence,
    HeuristicReferenceEvidence, HeuristicReferenceResolver, IndexMode, ManifestBuilder,
    ManifestDiagnosticKind, SourceSpan, StableSymbolId, StructuralFollowUpFile, SymbolDefinition,
    byte_offset_for_line_column, extract_php_source_evidence_from_source,
    extract_symbols_from_source, index_repository_with_runtime_config,
    inspect_syntax_tree_in_source, inspect_syntax_tree_with_follow_up_in_source,
    navigation_symbol_target_rank, php_declaration_relation_edges_for_relations,
    php_heuristic_implementation_candidates_for_target, register_symbol_definitions,
    resolve_php_target_evidence_edges,
};
use crate::languages::{
    FLUX_REGISTRY_VERSION, HeuristicImplementationStrategy, LanguageCapability,
    LanguageSupportCapability, SymbolLanguage, extract_blade_source_evidence_from_source,
    heuristic_implementation_strategy, heuristic_rust_implementation_candidates,
    parse_rust_impl_signature, parse_supported_language, resolve_blade_relation_evidence_edges,
    rust_enclosing_symbol_context, rust_navigation_query_hint_from_source,
    rust_relative_path_module_segments, rust_source_suffix_looks_like_call,
    supported_language_for_path,
};
use crate::manifest_validation::{
    RepositoryManifestFreshness, RepositorySemanticFreshness, repository_freshness_status,
};
use crate::path_class::{repository_path_class, repository_path_class_rank};
use crate::searcher::{
    HybridChannelWeights, ProjectionStoreService, SearchDiagnosticKind, SearchFilters,
    SearchHybridQuery, SearchRepositoryId, SearchTextQuery, TextSearcher,
    ValidatedManifestCandidateCache, compile_safe_regex,
};
use crate::settings::SemanticRuntimeCredentials;
use crate::settings::{FriggConfig, SemanticRuntimeConfig};
use crate::storage::{Storage, ensure_provenance_db_parent_dir, resolve_provenance_db_path};
use crate::workspace_file;
use rmcp::handler::server::common::reject_cursor;
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::tool::ToolCallContext;
use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::model::{
    CacheScope, CallToolResult, ContentBlock, ErrorCode, GetPromptResponse, Implementation,
    ReadResourceResponse, RequestMetaObject, ServerCapabilities, ServerConfig,
};
use rmcp::transport::{
    StreamableHttpServerConfig, StreamableHttpService,
    streamable_http_server::session::local::LocalSessionManager,
};
use rmcp::{
    ErrorData, Peer, RoleServer, ServerHandler, ServiceExt, tool, tool_handler, tool_router,
};
use serde_json::{Value, json};
use tokio::task;
use tracing::{info, warn};
use uuid::Uuid;

use crate::agent_directive;
#[cfg(feature = "playbook")]
use crate::mcp::advanced::deep_search::{
    DeepSearchHarness, DeepSearchPlaybook, DeepSearchTraceArtifact, DeepSearchTraceOutcome,
};
use crate::mcp::explorer::{
    DEFAULT_CONTEXT_LINES, DEFAULT_MAX_MATCHES, ExploreMatcher, ExploreScopeRequest,
    LossyLineSliceError, MAX_CONTEXT_LINES, line_window_around_anchor, validate_anchor,
    validate_cursor,
};
use crate::mcp::guidance::{
    ROUTING_GUIDE_PROMPT_NAME, ROUTING_STATS_RESOURCE_URI, SEMANTIC_MODELS_RESOURCE_URI,
    SHELL_GUIDANCE_RESOURCE_URI, SHELL_REPLACEMENT_MAP_RESOURCE_URI, SUPPORT_MATRIX_RESOURCE_URI,
    TOOL_SURFACE_RESOURCE_URI, guidance_prompts, policy_resources, read_guidance_prompt,
    read_policy_resource,
};
use crate::mcp::server_cache::{
    ByteLruCache, COMPILED_PATTERN_CACHE_MAX_BYTES, CachedHeuristicReferences,
    CachedPreciseGeneratorProbe, CachedRepositoryResponseFreshness,
    CachedWorkspacePreciseGeneration, FileContentSnapshot, HeuristicReferenceCacheKey,
    PreciseGeneratorProbeCacheKey, RepositoryFreshnessCacheScope, RepositoryResponseCacheFreshness,
    RepositoryResponseCacheFreshnessMode, RepositoryResponseFreshnessCacheKey, RuntimeCacheBudget,
    RuntimeCacheEvent, RuntimeCacheFamily, RuntimeCacheRegistry, RuntimeCacheTelemetry,
    SessionResultHandleCache, SessionResultHandleEntry, WorkspaceSemanticRefreshPlan,
};
use crate::mcp::server_state::{
    CachedPreciseGraph, DeterministicSignatureHasher, DirectPreciseNavigationTarget,
    DisambiguationRequiredSymbolTarget, ExploreExecution, FindReferencesExecution,
    FindReferencesResourceBudgets, LoadedScipFiles, NavigationTargetSelection,
    PRECISE_TOOL_LOOKUP_PHASE, PreciseArtifactFailureSample, PreciseCoverageMode,
    PreciseIngestStats, RankedFiles, RankedSymbolMatch, ReadFileExecution,
    RepositoryDiagnosticsSummary, RepositorySymbolCorpus, ResolvedNavigationTarget,
    ResolvedSymbolTarget, RuntimeTaskGuard, RuntimeTaskRegistry, ScipArtifactDigest,
    ScipArtifactDiscovery, ScipArtifactFormat, ScipFileSet, SearchHybridExecution,
    SearchSymbolExecution, SearchTextExecution, SymbolCandidate,
};
use crate::mcp::skill::{read_skill_file, skill};
use crate::mcp::tool_surface::{
    TOOL_SURFACE_PROFILE_ENV, ToolSurfaceParityDiff, ToolSurfaceProfile,
    active_runtime_tool_surface_profile, diff_runtime_against_profile_manifest,
    manifest_for_tool_surface_profile,
};
use crate::mcp::types::{
    CallHierarchyMatch, DocumentSymbolsParams, DocumentSymbolsResponse, ExploreMatch,
    ExploreMetadata, ExploreOperation, ExploreParams, ExploreResponse, ExploreWindow,
    FindDeclarationsParams, FindDeclarationsResponse, FindImplementationsParams,
    FindImplementationsResponse, FindReferencesParams, FindReferencesResponse,
    GoToDefinitionParams, GoToDefinitionResponse, ImpactBundleParams, ImpactBundleResponse,
    ImplementationMatch, IncomingCallsParams, IncomingCallsResponse, InspectSyntaxTreeParams,
    InspectSyntaxTreeResponse, ListFilesParams, ListFilesResponse, ListRepositoriesParams,
    ListRepositoriesResponse, NavigationAvailability, NavigationEdgeTrust, NavigationLocation,
    NavigationMode, NavigationTargetSelectionStatus, NavigationTargetSelectionSummary,
    OutgoingCallsParams, OutgoingCallsResponse, ReadFileParams, ReadFileResponse, ReadMatchParams,
    ReadMatchResponse, ReadPresentationMode, RecoveryFields, RepositorySummary, ResponseMode,
    RuntimeStatusSummary, RuntimeTaskKind, RuntimeTaskStatus, RuntimeTaskSummary,
    SearchBatchParams, SearchBatchResponse, SearchHybridChannelWeightsParams, SearchHybridMatch,
    SearchHybridParams, SearchHybridResponse, SearchPatternType, SearchStructuralParams,
    SearchStructuralResponse, SearchSymbolParams, SearchSymbolPathClass, SearchSymbolResponse,
    SearchTextParams, SearchTextResponse, ServiceStatusResponse, SyntaxTreeNodeItem,
    WRITE_CONFIRM_PARAM, WRITE_CONFIRMATION_REQUIRED_ERROR_CODE, WorkspaceAttachAction,
    WorkspaceAttachIndexMode, WorkspaceAttachParams, WorkspaceAttachResponse,
    WorkspaceCurrentParams, WorkspaceCurrentResponse, WorkspaceDetachParams,
    WorkspaceDetachResponse, WorkspaceDirtyScope, WorkspaceFreshnessSummary, WorkspaceIndexAction,
    WorkspaceIndexComponentState, WorkspaceIndexComponentSummary, WorkspaceIndexHealthSummary,
    WorkspaceIndexLifecyclePhase, WorkspaceIndexLifecycleSummary, WorkspaceIndexParams,
    WorkspaceIndexResponse, WorkspaceParams, WorkspacePostEditStrategy,
    WorkspacePreciseArtifactFailureSummary, WorkspacePreciseCoverageMode,
    WorkspacePreciseGenerationAction, WorkspacePreciseGenerationStatus,
    WorkspacePreciseGenerationSummary, WorkspacePreciseGeneratorState,
    WorkspacePreciseGeneratorSummary, WorkspacePreciseIngestState, WorkspacePreciseIngestSummary,
    WorkspacePreciseLifecyclePhase, WorkspacePreciseLifecycleSummary, WorkspacePreciseState,
    WorkspacePreciseSummary, WorkspacePrepareParams, WorkspacePrepareResponse,
    WorkspaceRecommendedAction, WorkspaceResolveMode, WorkspaceResponse,
    WorkspaceSnapshotFreshnessState, WorkspaceStorageIndexState, WorkspaceStorageSummary,
    ZeroHitDiagnostics, ZeroHitIndex, ZeroHitInput, ZeroHitReason, ZeroHitScope,
};
#[cfg(feature = "playbook")]
use crate::mcp::types::{
    PlaybookComposeCitationsParams, PlaybookComposeCitationsResponse, PlaybookReplayParams,
    PlaybookReplayResponse, PlaybookRunParams, PlaybookRunResponse,
};
use crate::mcp::workspace_registry::{AttachedWorkspace, WorkspaceRegistry};
use crate::settings::RuntimeProfile;

mod content;
mod errors;
mod execution;
pub(crate) use execution::{
    search_work_cancellation_token, search_work_should_stop, with_search_work_cancellation,
};
mod navigation_cache;
mod navigation_metadata;
mod navigation_precise;
mod navigation_resolution;
mod navigation_tools;
mod next_actions;
#[cfg(feature = "playbook")]
mod playbook;
mod precise_graph;
mod presentation;
mod provenance;
mod repository_use;
mod runtime_cache;
mod runtime_status;
mod search_tools;
mod sessionless;
mod symbol_index;
mod workspace;
mod workspace_freshness;
mod workspace_session;
use workspace_session::ResolvedFile;

pub use precise_graph::PreciseGenerationRun;

use repository_use::{CallUses, RepositoryUses};
use sessionless::{SessionlessCall, SessionlessState};

/// Aggregate counts from building repository symbol corpora for diagnostics benchmarks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SymbolCorpusBenchmarkSummary {
    pub repository_count: usize,
    pub source_file_count: usize,
    pub symbol_count: usize,
    pub php_evidence_files: usize,
    pub blade_evidence_files: usize,
}

/// Aggregate counts from building or reusing a workspace precise graph for diagnostics benchmarks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PreciseGraphBenchmarkSummary {
    pub artifact_count: usize,
    pub artifacts_ingested: usize,
    pub artifacts_failed: usize,
    pub precise_symbol_count: usize,
    pub precise_occurrence_count: usize,
    pub precise_relationship_count: usize,
    pub reused_cache: bool,
}

/// Completion status for a display-only MCP tool call event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolCallDisplayStatus {
    Ok,
    Failed,
}

impl ToolCallDisplayStatus {
    /// Wire-stable label for progress UIs (`ok` / `failed`).
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Failed => "failed",
        }
    }
}

/// Display-only summary emitted when an MCP tool call completes.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolCallDisplayEvent {
    pub tool_name: String,
    pub duration_ms: u64,
    pub status: ToolCallDisplayStatus,
    pub context_saved_percent: Option<f64>,
    pub session_id: String,
}

/// Callback used by CLI transports to mirror completed MCP tool calls in human progress output.
pub type ToolCallDisplaySink = Arc<dyn Fn(ToolCallDisplayEvent) + Send + Sync + 'static>;

/// Benchmark helper: build symbol corpora for an already-constructed MCP server.
#[doc(hidden)]
pub fn benchmark_build_symbol_corpora_for_server(
    server: &FriggMcpServer,
    repository_id: Option<&str>,
) -> crate::domain::FriggResult<SymbolCorpusBenchmarkSummary> {
    let corpora = server
        .collect_repository_symbol_corpora(repository_id)
        .map_err(|err| {
            FriggError::Internal(format!(
                "failed to build symbol corpora for benchmark: {err:?}"
            ))
        })?;
    let mut summary = SymbolCorpusBenchmarkSummary {
        repository_count: corpora.len(),
        source_file_count: 0,
        symbol_count: 0,
        php_evidence_files: 0,
        blade_evidence_files: 0,
    };
    for corpus in corpora {
        summary.source_file_count = summary
            .source_file_count
            .saturating_add(corpus.source_paths.len());
        summary.symbol_count = summary.symbol_count.saturating_add(corpus.symbols.len());
        summary.php_evidence_files = summary
            .php_evidence_files
            .saturating_add(corpus.php_evidence_by_relative_path.len());
        summary.blade_evidence_files = summary
            .blade_evidence_files
            .saturating_add(corpus.blade_evidence_by_relative_path.len());
    }
    Ok(summary)
}

/// Benchmark helper: adopt workspace roots from config, then build symbol corpora.
#[doc(hidden)]
pub fn benchmark_build_symbol_corpora(
    config: FriggConfig,
    repository_id: Option<&str>,
) -> crate::domain::FriggResult<SymbolCorpusBenchmarkSummary> {
    let server = FriggMcpServer::new(config);
    if server.attached_workspaces().is_empty() {
        let known = server.known_workspaces();
        let workspace = if let Some(repository_id) = repository_id {
            known
                .into_iter()
                .find(|workspace| workspace.repository_id == repository_id)
        } else {
            known.into_iter().next()
        }
        .ok_or_else(|| {
            FriggError::Internal(
                "failed to prepare benchmark server: no known workspace roots".to_owned(),
            )
        })?;
        server.adopt_workspace(&workspace, true).map_err(|err| {
            FriggError::Internal(format!("failed to adopt workspace for benchmark: {err:?}"))
        })?;
    }
    benchmark_build_symbol_corpora_for_server(&server, repository_id)
}

/// Benchmark helper: load or build the precise graph for one attached repository.
#[doc(hidden)]
pub fn benchmark_precise_graph_for_server(
    server: &FriggMcpServer,
    repository_id: &str,
) -> crate::domain::FriggResult<PreciseGraphBenchmarkSummary> {
    let mut roots = server
        .roots_for_repository(Some(repository_id))
        .map_err(|err| {
            FriggError::Internal(format!(
                "failed to resolve repository roots for precise benchmark: {err:?}"
            ))
        })?;
    roots.sort_by(|left, right| left.0.cmp(&right.0).then(left.1.cmp(&right.1)));
    let (_, root) = roots.into_iter().next().ok_or_else(|| {
        FriggError::Internal(
            "no attached workspace roots available for precise benchmark".to_owned(),
        )
    })?;
    let reused_cache = server.cached_precise_graph(repository_id, &root).is_some();
    let cached = server
        .precise_graph_for_repository_root(
            repository_id,
            &root,
            server.find_references_resource_budgets(),
        )
        .map_err(|err| {
            FriggError::Internal(format!(
                "failed to build precise graph for benchmark: {err:?}"
            ))
        })?;
    let counts = cached.graph.precise_counts();
    Ok(PreciseGraphBenchmarkSummary {
        artifact_count: cached.ingest_stats.artifacts_discovered,
        artifacts_ingested: cached.ingest_stats.artifacts_ingested,
        artifacts_failed: cached.ingest_stats.artifacts_failed,
        precise_symbol_count: counts.symbols,
        precise_occurrence_count: counts.occurrences,
        precise_relationship_count: counts.relationships,
        reused_cache,
    })
}

/// PHP helper family detected at a navigation cursor (translation/route/config/env).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::mcp::server) enum NavigationPhpHelperKind {
    Translation,
    Route,
    Config,
    Env,
}

/// Token-level hint extracted from a navigation path/line used to prefer precise or helper paths.
#[derive(Debug, Clone)]
pub(in crate::mcp::server) struct NavigationLocationTokenHint {
    symbol_query: String,
    relative_path: String,
    resolution_source: &'static str,
    helper_kind: Option<NavigationPhpHelperKind>,
    rust_hint: Option<crate::languages::RustNavigationQueryHint>,
}

/// Concrete streamable HTTP service type used when Frigg is exposed over MCP transport.
pub type FriggMcpService = StreamableHttpService<FriggMcpServer, LocalSessionManager>;

/// A run that could not start yet. The paths alone do not say which indexes to restore:
/// a single edit can follow the loss of several indexes, even of other languages.
#[derive(Default)]
struct PendingPreciseGeneration {
    changed: BTreeSet<String>,
    deleted: BTreeSet<String>,
    generators: BTreeSet<&'static str>,
}

type PendingPreciseDirtyPathMap = Arc<RwLock<BTreeMap<String, PendingPreciseGeneration>>>;

/// Orchestrates Frigg's public MCP tool surface over shared config, caches, session state,
/// provenance, and optional watch-backed refresh state.
#[derive(Clone)]
pub struct FriggMcpServer {
    config: Arc<FriggConfig>,
    /// Built when a client first needs it, because commands such as `index` have no client.
    tool_router: Arc<OnceLock<ToolRouter<Self>>>,
    tool_surface_profile: ToolSurfaceProfile,
    runtime_state: FriggMcpRuntimeState,
    session_state: FriggMcpSessionState,
    cache_state: FriggMcpCacheState,
    sessionless: Arc<SessionlessState>,
}

#[derive(Clone)]
struct FriggMcpRuntimeState {
    runtime_profile: RuntimeProfile,
    runtime_watch_active: bool,
    semantic_runtime_credentials: Option<SemanticRuntimeCredentials>,
    workspace_registry: Arc<RwLock<WorkspaceRegistry>>,
    watch_runtime: Arc<RwLock<Option<Arc<crate::watch::WatchRuntime>>>>,
    runtime_task_registry: Arc<RwLock<RuntimeTaskRegistry>>,
    validated_manifest_candidate_cache: Arc<RwLock<ValidatedManifestCandidateCache>>,
    searcher_projection_store_service: ProjectionStoreService,
    runtime_cache_registry: Arc<RwLock<RuntimeCacheRegistry>>,
    runtime_cache_telemetry: Arc<RwLock<BTreeMap<RuntimeCacheFamily, RuntimeCacheTelemetry>>>,
    precise_generation_status_cache:
        Arc<RwLock<BTreeMap<String, CachedWorkspacePreciseGeneration>>>,
    precise_generation_pending_dirty_paths: PendingPreciseDirtyPathMap,
    tool_call_display_sink: Arc<RwLock<Option<ToolCallDisplaySink>>>,
    /// Live session `result_handle` caches (Weak so closed HTTP sessions drop cleanly).
    /// Watch invalidation fans out here so multi-session HTTP clients stay honest.
    session_result_handle_caches: Arc<RwLock<Vec<Weak<RwLock<SessionResultHandleCache>>>>>,
    repository_uses: Arc<RepositoryUses>,
}

#[derive(Clone)]
struct FriggMcpSessionState {
    inner: Arc<FriggMcpSessionStateInner>,
    /// Set while a request without a session is served. Then `inner` only holds the default
    /// repository of that request.
    call: Option<Arc<SessionlessCall>>,
    /// Set while a tool call is served.
    uses: Option<Arc<CallUses>>,
}

struct FriggMcpSessionStateInner {
    display_session_id: String,
    runtime_state: FriggMcpRuntimeState,
    cache_state: FriggMcpCacheState,
    adopted_repository_ids: RwLock<BTreeSet<String>>,
    /// Repositories that this session opened by path, with the number in their close key.
    openings: Mutex<BTreeMap<String, u64>>,
    /// Whether the session has closed a repository. From then on, a call that names none must not
    /// get the working directory instead.
    closed_repository: AtomicBool,
    workspace_attach_states: RwLock<BTreeMap<String, WorkspaceAttachSessionState>>,
    session_default_repository_id: RwLock<Option<String>>,
    result_handles: Arc<RwLock<SessionResultHandleCache>>,
}

#[derive(Debug, Default)]
struct WorkspaceAttachSessionState {
    in_flight: usize,
    completed: bool,
    rollback_requested: bool,
    rollback_previous_default_repository_id: Option<String>,
    default_restore_requested: bool,
    default_restore_previous_default_repository_id: Option<String>,
    default_confirmed: bool,
}

/// The files at the last request without a watcher.
#[derive(PartialEq, Eq)]
struct UnwatchedFiles {
    root_signature: String,
    /// The snapshot that they matched.
    snapshot_id: Option<String>,
    /// A hash of their states if they matched none.
    states_hash: Option<u64>,
}

/// Build state of one repository's symbol corpus and SCIP data.
#[derive(Default)]
struct SymbolCorpusBuilds {
    reported: Mutex<ReportedFiles>,
    /// Held while the repository's corpus is built.
    latest: Mutex<LatestSymbolCorpus>,
    unwatched_files: Mutex<Option<UnwatchedFiles>>,
    /// Those of the unwatched files that could still change without another state.
    unsettled_files: Mutex<Vec<String>>,
    /// The last list of files and its signature. Hashing a long list takes milliseconds, and warm
    /// requests share one list.
    signature: Mutex<(std::sync::Weak<Vec<FileMetadataDigest>>, String)>,
    /// Held while the repository's SCIP files are loaded.
    precise_graph_load: Mutex<()>,
    own_indexes: Mutex<precise_graph::OwnIndexChecks>,
}

/// Files that may have changed since the cached corpus read them.
#[derive(Clone, Default)]
struct ReportedFiles {
    /// Repository-relative files and directories with the number of their last report. The empty
    /// path stands for the whole repository.
    paths: BTreeMap<String, u64>,
    reports: u64,
}

/// Newest corpus that requests waiting for a build may share.
#[derive(Default)]
struct LatestSymbolCorpus {
    /// `live_files_number` from before the corpus manifest was read.
    ticket: u64,
    corpus: std::sync::Weak<RepositorySymbolCorpus>,
}

#[derive(Clone)]
struct FriggMcpCacheState {
    /// The last corpus of each repository, which may be older than the files on disk.
    symbol_corpus_cache: Arc<RwLock<ByteLruCache<String, Arc<RepositorySymbolCorpus>>>>,
    symbol_corpus_builds: Arc<Mutex<BTreeMap<String, Arc<SymbolCorpusBuilds>>>>,
    /// SCIP data of each repository, which source edits leave valid.
    precise_graph_cache: Arc<RwLock<ByteLruCache<String, Arc<CachedPreciseGraph>>>>,
    repository_response_freshness_cache: Arc<
        RwLock<BTreeMap<RepositoryResponseFreshnessCacheKey, CachedRepositoryResponseFreshness>>,
    >,
    repository_response_freshness_cache_epoch: Arc<AtomicU64>,
    precise_generator_probe_cache:
        Arc<RwLock<BTreeMap<PreciseGeneratorProbeCacheKey, CachedPreciseGeneratorProbe>>>,
    heuristic_reference_cache:
        Arc<RwLock<BTreeMap<HeuristicReferenceCacheKey, CachedHeuristicReferences>>>,
    heuristic_reference_cache_epoch: Arc<AtomicU64>,
    compiled_safe_regex_cache: Arc<RwLock<ByteLruCache<String, regex::Regex>>>,
}

/// Timing and identity context for a read-only MCP tool call (provenance + display sink).
#[allow(clippy::enum_variant_names)]
#[derive(Debug, Clone)]
pub(super) struct ReadOnlyToolExecutionContext {
    pub(super) tool_name: &'static str,
    pub(super) repository_hint: Option<String>,
    pub(super) started_at: Instant,
    display_context_saved_percent: Arc<Mutex<Option<f64>>>,
}

/// Read-only execution bound to adopted workspaces and a response-cache freshness basis.
#[derive(Debug, Clone)]
pub(super) struct ScopedReadOnlyToolExecutionContext {
    #[cfg(test)]
    pub(super) base: ReadOnlyToolExecutionContext,
    pub(super) scoped_workspaces: Vec<AttachedWorkspace>,
    pub(super) scoped_repository_ids: Vec<String>,
    pub(super) cache_freshness: RepositoryResponseCacheFreshness,
}

impl FriggMcpServer {
    const PROVENANCE_MAX_TEXT_CHARS: usize = 512;
    const FIND_REFERENCES_MAX_SCIP_ARTIFACTS: usize = 2_048;
    const FIND_REFERENCES_MAX_SOURCE_FILES: usize = 20_000;
    const FIND_REFERENCES_SCIP_ARTIFACT_BYTES_MULTIPLIER: usize = 8;
    const FIND_REFERENCES_SOURCE_FILE_BYTES_MULTIPLIER: usize = 4;
    const FIND_REFERENCES_TOTAL_BYTES_MULTIPLIER: usize = 128;
    const FIND_REFERENCES_SCIP_MAX_ELAPSED_MS: u64 = 5_000;
    const FIND_REFERENCES_SOURCE_MAX_ELAPSED_MS: u64 = 5_000;
    const FIND_REFERENCES_MIN_SCIP_DOCUMENT_BUDGET: usize = 1_024;
    const FIND_REFERENCES_DOCUMENT_BUDGET_MULTIPLIER: usize = 512;
    const PRECISE_FAILURE_SAMPLE_LIMIT: usize = 8;
    const PRECISE_DISCOVERY_SAMPLE_LIMIT: usize = 16;
    const WORKSPACE_INDEX_RESPONSE_PATH_LIMIT: usize = 50;
    const SEARCH_STRUCTURAL_MAX_QUERY_CHARS: usize = 4_096;
    const PROVENANCE_MATCH_SAMPLE_LIMIT: usize = 4;
    const SYMBOL_CORPUS_CACHE_MAX_BYTES: usize = 256 * 1024 * 1024;
    const PRECISE_GRAPH_CACHE_MAX_BYTES: usize = 256 * 1024 * 1024;
    const REPOSITORY_RESPONSE_FRESHNESS_CACHE_MAX_ENTRIES: usize = 64;
    const PRECISE_GENERATOR_PROBE_CACHE_TTL: Duration = Duration::from_secs(30);
    const PRECISE_GENERATOR_PROBE_CACHE_MAX_ENTRIES: usize = 128;
    const SESSION_RESULT_HANDLE_TTL: Duration = Duration::from_secs(300);
    const SESSION_RESULT_HANDLE_MAX_ENTRIES: usize = 64;
    #[allow(dead_code)] // wired by the bounded surface handlers in later completeness tasks.
    const SESSION_CONTINUATION_TTL: Duration = Duration::from_secs(300);
    #[allow(dead_code)] // wired by the bounded surface handlers in later completeness tasks.
    const SESSION_CONTINUATION_MAX_ENTRIES: usize = 64;

    /// Constructs a stdio-ephemeral server; tool surface follows `FRIGG_MCP_TOOL_SURFACE_PROFILE`.
    pub fn new(config: FriggConfig) -> Self {
        let enable_extended_tools =
            active_runtime_tool_surface_profile() == ToolSurfaceProfile::Extended;
        Self::new_with_runtime_options(config, enable_extended_tools)
    }

    /// Constructs a server sharing an external runtime task registry and manifest-candidate cache.
    ///
    /// Tool surface still follows the process env profile; use `new_with_runtime_context` when the
    /// caller must pin core versus extended independently of env.
    pub fn new_with_runtime(
        config: FriggConfig,
        runtime_profile: RuntimeProfile,
        runtime_watch_active: bool,
        runtime_task_registry: Arc<RwLock<RuntimeTaskRegistry>>,
        validated_manifest_candidate_cache: Arc<RwLock<ValidatedManifestCandidateCache>>,
    ) -> Self {
        let enable_extended_tools =
            active_runtime_tool_surface_profile() == ToolSurfaceProfile::Extended;
        Self::new_with_runtime_context(
            config,
            enable_extended_tools,
            runtime_profile,
            runtime_watch_active,
            None,
            runtime_task_registry,
            validated_manifest_candidate_cache,
        )
    }

    /// Full constructor: tool-surface profile, transport profile, optional watch runtime, and
    /// shared process-wide task/cache handles used by long-lived HTTP and attached stdio hosts.
    #[allow(clippy::too_many_arguments)]
    pub fn new_with_runtime_context(
        config: FriggConfig,
        enable_extended_tools: bool,
        runtime_profile: RuntimeProfile,
        runtime_watch_active: bool,
        watch_runtime: Option<Arc<crate::watch::WatchRuntime>>,
        runtime_task_registry: Arc<RwLock<RuntimeTaskRegistry>>,
        validated_manifest_candidate_cache: Arc<RwLock<ValidatedManifestCandidateCache>>,
    ) -> Self {
        let workspace_registry = WorkspaceRegistry::from_startup_repositories(
            config.repositories().into_iter().map(|repository| {
                (
                    repository.repository_id.0,
                    repository.display_name,
                    repository.root_path,
                )
            }),
        );
        let tool_surface_profile = if enable_extended_tools {
            ToolSurfaceProfile::Extended
        } else {
            ToolSurfaceProfile::Core
        };
        let sessionless = SessionlessState::new(workspace_registry.startup_workspaces());
        let runtime_state = FriggMcpRuntimeState {
            runtime_profile,
            runtime_watch_active,
            semantic_runtime_credentials: None,
            workspace_registry: Arc::new(RwLock::new(workspace_registry)),
            watch_runtime: Arc::new(RwLock::new(watch_runtime)),
            runtime_task_registry,
            validated_manifest_candidate_cache,
            searcher_projection_store_service: ProjectionStoreService::new(),
            runtime_cache_registry: Arc::new(RwLock::new(RuntimeCacheRegistry::default())),
            runtime_cache_telemetry: Arc::new(RwLock::new(BTreeMap::new())),
            precise_generation_status_cache: Arc::new(RwLock::new(BTreeMap::new())),
            precise_generation_pending_dirty_paths: Arc::new(RwLock::new(BTreeMap::new())),
            tool_call_display_sink: Arc::new(RwLock::new(None)),
            session_result_handle_caches: Arc::new(RwLock::new(Vec::new())),
            repository_uses: Arc::default(),
        };
        let cache_state = FriggMcpCacheState {
            symbol_corpus_cache: Arc::new(RwLock::new(ByteLruCache::new(
                Self::SYMBOL_CORPUS_CACHE_MAX_BYTES,
            ))),
            symbol_corpus_builds: Arc::new(Mutex::new(BTreeMap::new())),
            precise_graph_cache: Arc::new(RwLock::new(ByteLruCache::new(
                Self::PRECISE_GRAPH_CACHE_MAX_BYTES,
            ))),
            repository_response_freshness_cache: Arc::new(RwLock::new(BTreeMap::new())),
            repository_response_freshness_cache_epoch: Arc::new(AtomicU64::new(0)),
            precise_generator_probe_cache: Arc::new(RwLock::new(BTreeMap::new())),
            heuristic_reference_cache: Arc::new(RwLock::new(BTreeMap::new())),
            heuristic_reference_cache_epoch: Arc::new(AtomicU64::new(0)),
            compiled_safe_regex_cache: Arc::new(RwLock::new(ByteLruCache::new(
                COMPILED_PATTERN_CACHE_MAX_BYTES,
            ))),
        };
        Self {
            config: Arc::new(config),
            tool_router: Arc::default(),
            tool_surface_profile,
            session_state: FriggMcpSessionState::new(&runtime_state, &cache_state),
            runtime_state,
            cache_state,
            sessionless: Arc::new(sessionless),
        }
    }

    /// Stdio-ephemeral constructor with an explicit core/extended tool-surface pin.
    pub fn new_with_runtime_options(config: FriggConfig, enable_extended_tools: bool) -> Self {
        Self::new_with_runtime_context(
            config,
            enable_extended_tools,
            RuntimeProfile::StdioEphemeral,
            false,
            None,
            Arc::new(RwLock::new(RuntimeTaskRegistry::new())),
            Arc::new(RwLock::new(ValidatedManifestCandidateCache::default())),
        )
    }

    /// Test/benchmark constructor that injects semantic runtime credentials after `new`.
    #[doc(hidden)]
    pub fn new_with_semantic_runtime_credentials(
        config: FriggConfig,
        credentials: SemanticRuntimeCredentials,
    ) -> Self {
        let mut server = Self::new(config);
        server.runtime_state.semantic_runtime_credentials = Some(credentials);
        server
    }

    /// The keys of embedding providers, from the environment unless the constructor got them.
    fn semantic_credentials(&self) -> SemanticRuntimeCredentials {
        self.runtime_state
            .semantic_runtime_credentials
            .clone()
            .unwrap_or_else(SemanticRuntimeCredentials::from_process_env)
    }

    /// Tool names currently registered on this process's MCP tool router (profile-filtered).
    pub fn runtime_registered_tool_names(&self) -> Vec<String> {
        self.tool_router()
            .list_all()
            .into_iter()
            .map(|tool| tool.name.into_owned())
            .collect::<Vec<_>>()
    }

    /// Returns process and startup-repository status without adopting a session or changing leases.
    pub fn service_status_snapshot(&self) -> ServiceStatusResponse {
        let repositories = self
            .startup_workspaces()
            .into_iter()
            .map(|workspace| self.public_repository_summary(&workspace))
            .collect();
        ServiceStatusResponse {
            schema_version: 1,
            frigg_version: env!("CARGO_PKG_VERSION").to_owned(),
            repositories,
            runtime: self.runtime_status_summary(),
        }
    }

    /// Diffs the live router against a profile manifest (missing/unexpected tool names).
    pub fn runtime_tool_surface_parity(
        &self,
        profile: ToolSurfaceProfile,
    ) -> ToolSurfaceParityDiff {
        let runtime_names = self.runtime_registered_tool_names();
        diff_runtime_against_profile_manifest(profile, &runtime_names)
    }

    /// Serves this instance over stdio until the peer disconnects.
    #[allow(clippy::result_large_err)]
    pub async fn serve_stdio(self) -> Result<(), rmcp::RmcpError> {
        let service = self.serve(rmcp::transport::stdio()).await?;
        service.waiting().await?;
        Ok(())
    }

    /// Streamable HTTP service that clones a fresh session state per accepted MCP session.
    pub fn streamable_http_service(self, config: StreamableHttpServerConfig) -> FriggMcpService {
        let mut sessions = LocalSessionManager::default();
        // By default every answer stays in memory for a minute after it was sent, in case the
        // client resumes its stream. A busy client would hold hundreds of megabytes that way.
        sessions.session_config.completed_cache_ttl = Duration::ZERO;
        StreamableHttpService::new(
            move || Ok(self.clone_for_new_session()),
            Arc::new(sessions),
            config,
        )
    }

    fn workspace_response(&self) -> WorkspaceResponse {
        let current_workspace = self.current_workspace();
        let repository = current_workspace
            .as_ref()
            .map(|workspace| self.public_repository_summary(workspace));
        let open = self
            .session_state
            .call
            .as_ref()
            .map(|call| call.open_repositories());
        let repositories = match open {
            // Others opened most of these, and describing each one reads its database.
            Some(_) => Vec::new(),
            None => self
                .visible_workspaces()
                .into_iter()
                .map(|workspace| self.public_repository_summary(&workspace))
                .collect(),
        };
        let (open_repositories, open_repository_total) = open.unzip();
        let runtime = self.runtime_status_summary();
        let watch_active = runtime.watch_active;
        let writing_index = current_workspace
            .as_ref()
            .is_some_and(|workspace| self.index_is_being_written(workspace));
        let freshness =
            self.workspace_freshness_summary(current_workspace.as_ref(), &runtime, writing_index);
        let compatibility = freshness.compatibility_projection();
        let routing_stats = crate::mcp::routing_stats::routing_stats_enabled()
            .then(crate::mcp::routing_stats::snapshot);
        let generating_precise = current_workspace.as_ref().is_some_and(|workspace| {
            let id = &workspace.repository_id;
            Self::has_active_task_of_kind(&runtime, id, RuntimeTaskKind::PreciseGenerate)
        });
        let creating_embeddings = current_workspace
            .as_ref()
            .is_some_and(|workspace| self.first_embeddings_are_being_created(workspace, &runtime));
        // Without a session, only the one open repository is the default of the next call.
        let is_default_of_next_call = open_repository_total.is_none_or(|total| total == 1);
        WorkspaceResponse {
            repository,
            session_default: current_workspace.is_some() && is_default_of_next_call,
            repositories,
            open_repositories: open_repositories.unwrap_or_default(),
            open_repository_total,
            runtime: Some(runtime),
            freshness: freshness.clone(),
            recommended_action: Some(compatibility.recommended_action),
            gate_hint: compatibility.gate_hint,
            index_hint: writing_index.then(|| {
                "The index of this repository is still being written. Until this hint is gone, \
                 symbol search, definitions, references, implementations and calls can lack \
                 results, and `search_hybrid` can rank worse. `search_text` already searches all \
                 files."
                    .to_owned()
            }),
            precise_hint: generating_precise.then(|| {
                "Precise navigation data is still being generated. Until this hint is gone, \
                 definitions, references, implementations and calls can be heuristic or incomplete."
                    .to_owned()
            }),
            precise_left_out: current_workspace
                .as_ref()
                .and_then(|workspace| self.why_languages_are_left_out(workspace)),
            semantic_hint: creating_embeddings.then(|| {
                "The embeddings of this repository are still being created. Until this hint is \
                 gone, `search_hybrid` ranks without them."
                    .to_owned()
            }),
            working_tree_dirty: Some(freshness.dirty_scope != WorkspaceDirtyScope::Clean),
            changed_paths_since_snapshot: freshness.changed_paths_since_snapshot.clone(),
            watch_active: Some(watch_active),
            fresh_enough_for: Some(compatibility.fresh_enough_for),
            lexical_ready: None,
            semantic_ready: None,
            routing_stats,
            close_key: None,
            closing: None,
        }
    }

    /// Whether an index run is active and the search data of the current files is not complete yet.
    /// While the watcher indexes an edit, its list of changed files says what can be outdated.
    fn index_is_being_written(&self, workspace: &AttachedWorkspace) -> bool {
        let is_opening = self.has_active_task(workspace, RuntimeTaskKind::WorkspaceIndex);
        if !is_opening && !self.has_active_task(workspace, RuntimeTaskKind::ChangedIndex) {
            return false;
        }
        let Some(searchable) = Self::newest_searchable_snapshot(workspace) else {
            return true;
        };
        let mut lexical_runtime = self.config.semantic_runtime.clone();
        lexical_runtime.enabled = false;
        is_opening
            && !matches!(
                self.workspace_repository_freshness_status(workspace, &lexical_runtime),
                Ok(status) if status.manifest == RepositoryManifestFreshness::Ready
                    && status.snapshot_id == Some(searchable)
            )
    }

    /// Why `search_hybrid` and navigation have no index to use, not even an earlier one.
    fn index_gap(&self, workspace: &AttachedWorkspace) -> Option<IndexGap> {
        // Asked first, because a run that ends in between leaves an index.
        let is_being_written = [
            RuntimeTaskKind::WorkspaceIndex,
            RuntimeTaskKind::ChangedIndex,
        ]
        .into_iter()
        .any(|kind| self.has_active_task(workspace, kind));
        match Self::newest_searchable_snapshot(workspace) {
            Some(_) => None,
            None if is_being_written => Some(IndexGap::BeingWritten),
            None => Some(IndexGap::NotIndexed),
        }
    }

    /// Adds the notice to an answer that had to do without an index, if one of its repositories has
    /// none and none is being written.
    fn announce_if_not_indexed<'a>(
        &self,
        recovery: &mut RecoveryFields,
        repository_ids: impl IntoIterator<Item = &'a str>,
        is_empty: bool,
    ) {
        let not_indexed = repository_ids
            .into_iter()
            .filter_map(|id| self.workspace_by_repository_id(id))
            .find(|workspace| self.index_gap(workspace) == Some(IndexGap::NotIndexed));
        if let Some(workspace) = not_indexed {
            recovery.announce_missing_index(&workspace.root.display().to_string(), is_empty);
        }
    }

    fn has_active_task(&self, workspace: &AttachedWorkspace, kind: RuntimeTaskKind) -> bool {
        self.runtime_state
            .runtime_task_registry
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .has_active_task_for_repository(kind, &workspace.repository_id)
    }

    fn newest_searchable_snapshot(workspace: &AttachedWorkspace) -> Option<String> {
        if !workspace.db_path.exists() {
            return None;
        }
        Storage::new(&workspace.db_path)
            .load_newest_searchable_snapshot_id(
                &workspace.runtime_repository_id,
                &crate::searcher::required_retrieval_projection_versions(),
            )
            .ok()?
    }

    /// Whether embeddings are on their way and `search_hybrid` has none to use meanwhile.
    fn first_embeddings_are_being_created(
        &self,
        workspace: &AttachedWorkspace,
        runtime: &RuntimeStatusSummary,
    ) -> bool {
        let semantic = &self.config.semantic_runtime;
        let (true, Some(provider), Some(model)) = (
            semantic.enabled,
            semantic.provider,
            semantic.normalized_model(),
        ) else {
            return false;
        };
        let Ok(model) =
            crate::embeddings::provider_factory::canonical_provider_model(provider, model)
        else {
            return false;
        };
        let is_active =
            |kind| Self::has_active_task_of_kind(runtime, &workspace.repository_id, kind);
        // Opening a repository creates them after the index.
        (is_active(RuntimeTaskKind::SemanticRefresh) || is_active(RuntimeTaskKind::WorkspaceIndex))
            && !matches!(
                Storage::new(&workspace.db_path).load_semantic_head_for_repository_model(
                    &workspace.runtime_repository_id,
                    provider.as_str(),
                    &model,
                ),
                Ok(Some(_))
            )
    }

    fn has_active_task_of_kind(
        runtime: &RuntimeStatusSummary,
        repository_id: &str,
        kind: RuntimeTaskKind,
    ) -> bool {
        runtime
            .active_tasks
            .iter()
            .any(|task| task.kind == kind && task.repository_id == repository_id)
    }

    /// Captures handler facts once, then delegates all public freshness and compatibility state
    /// to the side-effect-free transition table.
    fn workspace_freshness_summary(
        &self,
        current_workspace: Option<&AttachedWorkspace>,
        runtime: &RuntimeStatusSummary,
        writing_index: bool,
    ) -> WorkspaceFreshnessSummary {
        let (snapshot_state, storage_available, dirty_scope, changed_paths_since_snapshot) =
            match current_workspace {
                None => (
                    WorkspaceSnapshotFreshnessState::Detached,
                    None,
                    WorkspaceDirtyScope::Clean,
                    Vec::new(),
                ),
                Some(workspace) => {
                    let storage = Self::workspace_storage_summary(workspace);
                    let changed_paths =
                        self.changed_paths_since_snapshot_for_gate(&workspace.repository_id);
                    let dirty_scope = if !changed_paths.is_empty() {
                        WorkspaceDirtyScope::KnownChangedPaths
                    } else if self.workspace_has_dirty_root(workspace) {
                        WorkspaceDirtyScope::UnknownRepositoryDirtiness
                    } else {
                        WorkspaceDirtyScope::Clean
                    };
                    let snapshot_state = match storage.index_state {
                        WorkspaceStorageIndexState::MissingDb => {
                            WorkspaceSnapshotFreshnessState::Missing
                        }
                        WorkspaceStorageIndexState::Uninitialized => {
                            WorkspaceSnapshotFreshnessState::Uninitialized
                        }
                        WorkspaceStorageIndexState::Ready => WorkspaceSnapshotFreshnessState::Ready,
                        WorkspaceStorageIndexState::Error => WorkspaceSnapshotFreshnessState::Error,
                    };
                    (
                        snapshot_state,
                        Some(storage.exists),
                        dirty_scope,
                        changed_paths,
                    )
                }
            };
        let watch_status = runtime
            .watch_status
            .clone()
            .expect("runtime status always captures watch status");

        let mut freshness = workspace_freshness::derive_workspace_freshness(
            &workspace_freshness::WorkspaceFreshnessInput {
                snapshot_state,
                storage_available,
                dirty_scope,
                changed_paths_since_snapshot,
                transport: match runtime.profile {
                    crate::settings::RuntimeProfile::StdioEphemeral
                    | crate::settings::RuntimeProfile::StdioAttached => {
                        crate::settings::RuntimeTransportKind::Stdio
                    }
                    crate::settings::RuntimeProfile::HttpLoopbackService => {
                        crate::settings::RuntimeTransportKind::LoopbackHttp
                    }
                    crate::settings::RuntimeProfile::HttpRemoteService => {
                        crate::settings::RuntimeTransportKind::RemoteHttp
                    }
                },
                runtime_profile: runtime.profile,
                configured_watch_mode: self.config.watch.mode,
                watch_status,
                live_tool_names: runtime.tools_exposed.clone(),
            },
        );
        let preparation_active = current_workspace.is_some_and(|workspace| {
            let id = &workspace.repository_id;
            Self::has_active_task_of_kind(runtime, id, RuntimeTaskKind::WorkspaceIndex)
        });
        if preparation_active || writing_index {
            // The attach coordinator owns recovery. Do not teach the next agent turn that it
            // must run a redundant CLI index while that coordinator is still making progress.
            freshness.snapshot.state = WorkspaceSnapshotFreshnessState::Ready;
            freshness.snapshot.storage_available = Some(true);
            freshness.post_edit.strategy = WorkspacePostEditStrategy::UseSnapshot;
            freshness.dirty_scope = WorkspaceDirtyScope::Clean;
            freshness.changed_paths_since_snapshot.clear();
        }
        if writing_index {
            workspace_freshness::expect_gaps_until_index_is_written(&mut freshness);
        }
        freshness
    }

    /// Best-effort index freshness block for zero-hit recovery.
    ///
    /// Populates `ZeroHitIndex` from storage summary + gate dirty signals for the given public
    /// repository ids. When `repository_ids` is empty, falls back to the session current
    /// workspace, then any visible workspaces. Returns `None` when no workspace signal exists.
    pub(crate) fn zero_hit_index_for_repositories(
        &self,
        repository_ids: &[String],
    ) -> Option<ZeroHitIndex> {
        let workspaces = self.workspaces_for_zero_hit_index(repository_ids);
        if workspaces.is_empty() {
            return None;
        }

        let primary = self
            .current_workspace()
            .and_then(|current| {
                workspaces
                    .iter()
                    .find(|workspace| workspace.repository_id == current.repository_id)
                    .cloned()
            })
            .unwrap_or_else(|| workspaces[0].clone());

        // Capture this once and reuse the workspace transition table rather than attempting to
        // re-derive stale/readiness semantics for zero-hit diagnostics.
        let runtime = self.runtime_status_summary();
        let writing_index = self.index_is_being_written(&primary);
        let freshness = self.workspace_freshness_summary(Some(&primary), &runtime, writing_index);

        let storage = Self::workspace_storage_summary(&primary);
        let index_state =
            Some(Self::workspace_storage_index_state_label(storage.index_state).to_owned());

        let mut changed_paths = Vec::new();
        let mut working_tree_dirty = false;
        for workspace in &workspaces {
            if self.workspace_has_dirty_root(workspace) {
                working_tree_dirty = true;
            }
            for path in self.changed_paths_since_snapshot_for_gate(&workspace.repository_id) {
                changed_paths.push(path);
            }
        }
        changed_paths.sort();
        changed_paths.dedup();
        if changed_paths.len() > 32 {
            changed_paths.truncate(32);
        }
        if !changed_paths.is_empty() {
            working_tree_dirty = true;
        }

        let stale_warning = if working_tree_dirty {
            if changed_paths.is_empty() {
                Some("working tree dirty; recent edits may not be indexed".to_owned())
            } else {
                let preview = changed_paths
                    .iter()
                    .take(3)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ");
                let extra = changed_paths.len().saturating_sub(3);
                Some(if extra == 0 {
                    format!("pending changes may not be indexed: {preview}")
                } else {
                    format!("pending changes may not be indexed: {preview} (+{extra} more)")
                })
            }
        } else {
            None
        };

        let index = ZeroHitIndex {
            index_state,
            last_index_success_at: None,
            working_tree_dirty: Some(working_tree_dirty),
            changed_paths_since_snapshot: changed_paths,
            stale_warning,
            freshness: Some(freshness),
        };
        (!index.is_empty()).then_some(index)
    }

    fn workspaces_for_zero_hit_index(&self, repository_ids: &[String]) -> Vec<AttachedWorkspace> {
        if !repository_ids.is_empty() {
            let mut workspaces = Vec::new();
            let mut seen = BTreeSet::new();
            for repository_id in repository_ids {
                let repository_id = repository_id.trim();
                if repository_id.is_empty() || !seen.insert(repository_id.to_owned()) {
                    continue;
                }
                if let Some(workspace) = self.workspace_by_repository_id(repository_id) {
                    workspaces.push(workspace);
                }
            }
            if !workspaces.is_empty() {
                return workspaces;
            }
        }

        if let Some(current) = self.current_workspace() {
            return vec![current];
        }

        self.visible_workspaces()
    }

    fn workspace_storage_index_state_label(state: WorkspaceStorageIndexState) -> &'static str {
        match state {
            WorkspaceStorageIndexState::MissingDb => "missing_db",
            WorkspaceStorageIndexState::Uninitialized => "uninitialized",
            WorkspaceStorageIndexState::Ready => "ready",
            WorkspaceStorageIndexState::Error => "error",
        }
    }

    /// Best-effort dirty paths for the workspace gate.
    ///
    /// Prefer precise-generation pending dirty paths (watch/hot reindex queue). Paths are
    /// path-scoped only — `use_live_disk_for_touched_files` never licenses repo-wide grep.
    fn changed_paths_since_snapshot_for_gate(&self, repository_id: &str) -> Vec<String> {
        let pending = self
            .runtime_state
            .precise_generation_pending_dirty_paths
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        pending
            .get(repository_id)
            .map(|request| {
                let mut paths = request
                    .changed
                    .iter()
                    .chain(request.deleted.iter())
                    .take(32)
                    .cloned()
                    .collect::<Vec<_>>();
                paths.sort();
                paths.dedup();
                paths
            })
            .unwrap_or_default()
    }

    /// Test/helper: record dirty paths so workspace gate can surface them without a full watch cycle.
    #[doc(hidden)]
    pub fn test_record_gate_dirty_paths(
        &self,
        repository_id: &str,
        changed_paths: &[String],
        deleted_paths: &[String],
    ) {
        let mut pending = self
            .runtime_state
            .precise_generation_pending_dirty_paths
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Self::record_pending_precise_dirty_paths_locked(
            &mut pending,
            repository_id,
            changed_paths,
            deleted_paths,
            &[],
        );
    }

    /// Test/helper: mark validated-manifest dirty root so the gate sees a lagging index.
    #[doc(hidden)]
    pub fn test_mark_workspace_dirty_root(&self, root: &std::path::Path) {
        self.runtime_state
            .validated_manifest_candidate_cache
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .mark_dirty_root(root);
    }

    /// Adopts the repository of a `workspace` call. Returns the key that closes it again when the
    /// call opened it by path.
    async fn ensure_workspace_for_status(
        &self,
        params: &WorkspaceParams,
    ) -> Result<Option<String>, ErrorData> {
        if let Some(call) = &self.session_state.call {
            return self.select_workspace_without_session(call, params).await;
        }
        let set_default = params.set_default.unwrap_or(true);
        let resolve_mode = params.resolve_mode.unwrap_or(WorkspaceResolveMode::GitRoot);
        let target_path = params.path.as_deref();
        let target_repository_id = params.repository_id.as_deref();

        if target_path.is_some() || target_repository_id.is_some() {
            let outcome = self.attach_workspace_target_internal(
                target_path,
                target_repository_id,
                set_default,
                resolve_mode,
                WorkspaceAttachIndexMode::Ensure,
            )?;
            let repository_id = outcome.response.repository.repository_id.clone();
            let workspace = self.workspace_by_repository_id(&repository_id);
            if let Some(workspace) = &workspace {
                let (index_lifecycle, index_summary) = self
                    .ensure_workspace_index_for_attach(workspace, true, Duration::from_secs(10))
                    .await;
                let _ = (index_lifecycle, index_summary);
            }
            if let Some(guard) = outcome.rollback_guard {
                guard.disarm();
            }
            return Ok(workspace
                .filter(|_| target_path.is_some())
                .and_then(|workspace| self.close_key_for_session(&workspace)));
        }

        let adopted_workspaces = self.attached_workspaces();
        if self.current_repository_id().is_some() || !adopted_workspaces.is_empty() {
            for workspace in &adopted_workspaces {
                self.watch_replaced_directory(workspace);
                self.repeat_stopped_index_run(workspace);
            }
            return Ok(None);
        }

        let auto_adoptable_workspaces = self.auto_adoptable_workspaces();
        if let [workspace] = auto_adoptable_workspaces.as_slice() {
            self.adopt_workspace(workspace, true)?;
            self.repeat_stopped_index_run(workspace);
            return Ok(None);
        }

        if !self.has_closed_repository()
            && let Ok(current_dir) = std::env::current_dir()
        {
            let current_dir = current_dir.display().to_string();
            let outcome = self.attach_workspace_target_internal(
                Some(&current_dir),
                None,
                true,
                WorkspaceResolveMode::GitRoot,
                WorkspaceAttachIndexMode::Ensure,
            )?;
            let repository_id = outcome.response.repository.repository_id.clone();
            if let Some(workspace) = self.workspace_by_repository_id(&repository_id) {
                let (index_lifecycle, index_summary) = self
                    .ensure_workspace_index_for_attach(&workspace, true, Duration::from_secs(10))
                    .await;
                let _ = (index_lifecycle, index_summary);
            }
            if let Some(guard) = outcome.rollback_guard {
                guard.disarm();
            }
        }

        Ok(None)
    }
}

#[tool_router(router = all_tools)]
impl FriggMcpServer {
    /// Workspace freshness gate and the way to open and close repositories: compact status, optional
    /// path/`repository_id` to use, and auto-adoption when a session has none. Prefer this before
    /// repo-aware tools in multi-root work.
    #[tool(
        name = "workspace",
        description = "Show open repositories. Open one by path once, use its repository_id after that, and pass its close_key at the end.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = false
        )
    )]
    pub async fn workspace(
        &self,
        params: Parameters<WorkspaceParams>,
    ) -> Result<Json<WorkspaceResponse>, ErrorData> {
        let params = params.0;
        let repository_hint = params.repository_id.clone();
        let started_at = Instant::now();
        let response = if let Some(close_key) = &params.close_key {
            if params.path.is_some() || params.repository_id.is_some() {
                return Err(Self::invalid_params(
                    "close_key cannot be combined with path or repository_id",
                    None,
                ));
            }
            // The last holder of a repository frees its caches, which takes a while.
            let server = self.clone();
            let close_key = close_key.clone();
            let closing = task::spawn_blocking(move || server.close_workspace(&close_key))
                .await
                .map_err(|err| {
                    Self::internal(format!("closing a repository failed: {err}"), None)
                })??;
            WorkspaceResponse {
                closing: Some(closing),
                ..self.workspace_response()
            }
        } else {
            let close_key = self.ensure_workspace_for_status(&params).await?;
            WorkspaceResponse {
                close_key,
                ..self.workspace_response()
            }
        };
        let repository_ids = response
            .repositories
            .iter()
            .map(|repository| &repository.repository_id)
            .chain(
                response
                    .open_repositories
                    .iter()
                    .map(|repository| &repository.repository_id),
            )
            .cloned()
            .collect::<Vec<_>>();
        let current_repository_id = response
            .repository
            .as_ref()
            .map(|repository| repository.repository_id.clone());
        let finalization = self.tool_execution_finalization(
            json!({
                "repository_id": current_repository_id,
                "repository_ids": repository_ids.clone(),
                "session_default": response.session_default,
                "runtime_profile": response
                    .runtime
                    .as_ref()
                    .map(|runtime| runtime.profile.as_str().to_owned()),
                "watch_active": response.runtime.as_ref().map(|runtime| runtime.watch_active),
                "active_task_count": response
                    .runtime
                    .as_ref()
                    .map(|runtime| runtime.active_tasks.len()),
                "recent_task_count": response
                    .runtime
                    .as_ref()
                    .map(|runtime| runtime.recent_tasks.len()),
            }),
            Some(FriggMcpServer::provenance_normalized_workload_metadata(
                "workspace",
                &repository_ids,
                WorkloadPrecisionMode::Exact,
                None,
                None,
                None,
            )),
        );
        let result = Ok(Json(response));
        let provenance_result = self
            .record_provenance_blocking(
                "workspace",
                repository_hint.as_deref(),
                json!({
                    "path": params.path.as_deref().map(Self::bounded_text),
                    "repository_id": params.repository_id,
                    "set_default": params.set_default,
                    "resolve_mode": params.resolve_mode,
                }),
                finalization.source_refs,
                &result,
            )
            .await;
        self.finalize_with_provenance_timed(
            "workspace",
            started_at,
            result,
            provenance_result,
            None,
        )
    }

    /// Enumerate session-visible repositories (adopted + startup-known) with compact watch/storage.
    #[tool(
        name = "list_repositories",
        description = "List session-visible repositories with compact session, watch, and storage state.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true
        )
    )]
    pub async fn list_repositories(
        &self,
        params: Parameters<ListRepositoriesParams>,
    ) -> Result<Json<ListRepositoriesResponse>, ErrorData> {
        let _params = params.0;
        let execution_context = self.read_only_tool_execution_context("list_repositories", None);
        let execution_context_for_blocking = execution_context.clone();
        let server = self.clone();
        let (result, provenance_result) = self
            .run_read_only_tool_blocking(&execution_context, move || {
                let repositories = server
                    .visible_workspaces()
                    .into_iter()
                    .map(|workspace| server.public_repository_summary(&workspace))
                    .collect::<Vec<_>>();
                let repository_ids = repositories
                    .iter()
                    .map(|repo| repo.repository_id.clone())
                    .collect::<Vec<_>>();

                let response = ListRepositoriesResponse { repositories };
                let finalization = server.tool_execution_finalization(
                    json!({
                        "repository_ids": repository_ids,
                    }),
                    Some(
                        execution_context_for_blocking.normalized_workload(
                            &response
                                .repositories
                                .iter()
                                .map(|repo| repo.repository_id.clone())
                                .collect::<Vec<_>>(),
                            WorkloadPrecisionMode::Exact,
                        ),
                    ),
                );
                let result = Ok(Json(response));
                let provenance_result = server.record_provenance_with_outcome(
                    "list_repositories",
                    None,
                    json!({}),
                    finalization.source_refs,
                    Self::provenance_outcome(&result),
                );
                (result, provenance_result)
            })
            .await?;
        self.finalize_read_only_tool(&execution_context, result, provenance_result)
    }

    /// Path inventory under an adopted repository; completeness + snapshot-bound continuation.
    /// Content discovery belongs on `search_text` / `search_symbol`, not this tool.
    #[tool(
        name = "list_files",
        description = "List repository files with filters. Pages expose completeness and snapshot-bound continuation; use search_text/search_symbol for content.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true
        )
    )]
    pub async fn list_files(
        &self,
        params: Parameters<ListFilesParams>,
    ) -> Result<Json<ListFilesResponse>, ErrorData> {
        self.list_files_impl(params.0).await
    }

    /// Explicit session adoption for a path or `repository_id`, with index ensure and precise
    /// lifecycle summary. Prefer unified `workspace` for status + auto-adopt in normal loops.
    #[tool(
        name = "workspace_attach",
        description = "Adopt a repository into this session. Use this before repo-aware tools when detached or when you want a stable default repository.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = false
        )
    )]
    pub async fn workspace_attach(
        &self,
        params: Parameters<WorkspaceAttachParams>,
    ) -> Result<Json<WorkspaceAttachResponse>, ErrorData> {
        let params = params.0;
        let set_default = params.set_default.unwrap_or(true);
        let resolve_mode = params.resolve_mode.unwrap_or(WorkspaceResolveMode::GitRoot);
        let index_mode = WorkspaceAttachIndexMode::Ensure;
        let wait_for_index = true;
        let index_timeout = Duration::from_secs(10);
        let started_at = Instant::now();
        info!(
            requested_path = params.path.as_deref().unwrap_or(""),
            requested_repository_id = params.repository_id.as_deref().unwrap_or(""),
            set_default,
            resolve_mode = ?resolve_mode,
            "workspace attach started"
        );
        let attach_path = params.path.as_deref();
        let attach_outcome = match self.attach_workspace_target_internal(
            attach_path,
            params.repository_id.as_deref(),
            set_default,
            resolve_mode,
            index_mode,
        ) {
            Ok(response) => response,
            Err(err) => {
                warn!(
                    requested_path = params.path.as_deref().unwrap_or(""),
                    requested_repository_id = params.repository_id.as_deref().unwrap_or(""),
                    set_default,
                    resolve_mode = ?resolve_mode,
                    duration_ms = started_at.elapsed().as_millis() as u64,
                    error = %err.message,
                    "workspace attach failed"
                );
                return Err(err);
            }
        };
        let rollback_guard = attach_outcome.rollback_guard;
        let mut response = attach_outcome.response;
        if matches!(index_mode, WorkspaceAttachIndexMode::Ensure) {
            let repository_id = response.repository.repository_id.clone();
            if let Some(workspace) = self.workspace_by_repository_id(&repository_id) {
                let (index_lifecycle, index_summary) = self
                    .ensure_workspace_index_for_attach(&workspace, wait_for_index, index_timeout)
                    .await;
                response.index_lifecycle = index_lifecycle;
                let _ = index_summary;
                let precise_generation_action = WorkspacePreciseGenerationAction::NotApplicable;
                let mut repository = self.public_repository_summary(&workspace);
                let storage = repository
                    .storage
                    .clone()
                    .unwrap_or_else(|| Self::workspace_storage_summary(&workspace));
                repository.storage = None;
                let precise = self.workspace_precise_summary_for_workspace(
                    &workspace,
                    Some(precise_generation_action),
                );
                response.repository = repository;
                response.storage = storage;
                response.precise = precise.clone();
                response.precise_lifecycle = self.workspace_precise_lifecycle_summary(
                    &workspace,
                    precise_generation_action,
                    &precise,
                    false,
                    false,
                );
            }
        }
        if let Err(err) =
            self.ensure_workspace_attach_still_adopted(&response.repository.repository_id)
        {
            warn!(
                repository_id = %response.repository.repository_id,
                root = %response.repository.root_path,
                duration_ms = started_at.elapsed().as_millis() as u64,
                error = %err.message,
                "workspace attach cancelled before completion"
            );
            return Err(err);
        }
        info!(
            repository_id = %response.repository.repository_id,
            root = %response.repository.root_path,
            action = ?response.action,
            resolution = ?response.resolution,
            session_default = response.session_default,
            precise_state = ?response.precise.state,
            precise_generation_action = ?response.precise.generation_action,
            precise_phase = ?response.precise_lifecycle.phase,
            index_phase = ?response.index_lifecycle.phase,
            index_mode = ?response.index_lifecycle.mode,
            duration_ms = started_at.elapsed().as_millis() as u64,
            "workspace attach completed"
        );
        let finalization = self.tool_execution_finalization(
            json!({
                "repository_id": response.repository.repository_id.clone(),
                "root_path": response.repository.root_path.clone(),
                "resolved_from": response.resolved_from.clone(),
                "resolution": response.resolution,
                "session_default": response.session_default,
                "storage": {
                    "db_path": response.storage.db_path.clone(),
                    "exists": response.storage.exists,
                    "initialized": response.storage.initialized,
                    "index_state": response.storage.index_state,
                },
                "precise_lifecycle": {
                    "phase": response.precise_lifecycle.phase,
                    "waited_for_completion": response.precise_lifecycle.waited_for_completion,
                    "generation_action": response.precise_lifecycle.generation_action,
                },
            }),
            Some(FriggMcpServer::provenance_normalized_workload_metadata(
                "workspace_attach",
                std::slice::from_ref(&response.repository.repository_id),
                WorkloadPrecisionMode::Exact,
                None,
                None,
                None,
            )),
        );
        let result = Ok(Json(response.clone()));
        let provenance_result = self
            .record_provenance_blocking(
                "workspace_attach",
                None,
                json!({
                    "path": params.path.as_deref().map(Self::bounded_text),
                    "repository_id": params.repository_id,
                    "set_default": params.set_default,
                    "resolve_mode": params.resolve_mode,
                    "wait_for_precise": params.wait_for_precise,
                }),
                finalization.source_refs,
                &result,
            )
            .await;
        if let Some(guard) = rollback_guard {
            guard.disarm();
        }
        self.finalize_with_provenance_timed(
            "workspace_attach",
            started_at,
            result,
            provenance_result,
            None,
        )
    }

    /// Drop session adoption for a repository and release its watch lease when no other lease holds.
    #[tool(
        name = "workspace_detach",
        description = "Remove a repository from this session and release its watch lease when applicable.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = false
        )
    )]
    pub async fn workspace_detach(
        &self,
        params: Parameters<WorkspaceDetachParams>,
    ) -> Result<Json<WorkspaceDetachResponse>, ErrorData> {
        let params = params.0;
        let started_at = Instant::now();
        let repository_id = match params
            .repository_id
            .or_else(|| self.current_repository_id())
        {
            Some(repository_id) => repository_id,
            None => {
                let attached = self.attached_workspaces();
                if attached.is_empty() {
                    return Err(Self::no_attached_workspaces_error("workspace_detach"));
                }
                return Err(Self::workspace_detach_requires_repository_id_error(
                    &attached,
                ));
            }
        };
        let detached = self.detach_workspace(&repository_id)?;
        let Some(workspace) = detached else {
            return Err(Self::resource_not_found(
                "repository_id is not adopted in this session",
                Some(json!({ "repository_id": repository_id })),
            ));
        };
        let response = WorkspaceDetachResponse {
            repository_id: workspace.repository_id.clone(),
            session_default: self.current_repository_id().as_deref()
                == Some(workspace.repository_id.as_str()),
            detached: true,
        };
        let finalization = self.tool_execution_finalization(
            json!({
                "repository_id": response.repository_id,
                "detached": response.detached,
                "session_default": response.session_default,
            }),
            Some(FriggMcpServer::provenance_normalized_workload_metadata(
                "workspace_detach",
                std::slice::from_ref(&workspace.repository_id),
                WorkloadPrecisionMode::Exact,
                None,
                None,
                None,
            )),
        );
        let result = Ok(Json(response));
        let provenance_result = self
            .record_provenance_blocking(
                "workspace_detach",
                None,
                json!({ "repository_id": repository_id }),
                finalization.source_refs,
                &result,
            )
            .await;
        self.finalize_with_provenance_timed(
            "workspace_detach",
            started_at,
            result,
            provenance_result,
            None,
        )
    }

    /// Initialize ignored `.frigg/` repository state and adopt the workspace; confirmation-gated.
    #[tool(
        name = "workspace_prepare",
        description = "Initialize Frigg repository state and adopt it into this session; requires confirmation.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = false
        )
    )]
    pub async fn workspace_prepare(
        &self,
        meta: RequestMetaObject,
        client: Peer<RoleServer>,
        params: Parameters<WorkspacePrepareParams>,
    ) -> Result<Json<WorkspacePrepareResponse>, ErrorData> {
        let params = params.0;
        Self::require_confirm("workspace_prepare", params.confirm)?;
        let set_default = params.set_default.unwrap_or(true);
        let resolve_mode = params.resolve_mode.unwrap_or(WorkspaceResolveMode::GitRoot);
        let started_at = Instant::now();
        let (workspace, resolved_from, resolution, _resolution_guard) = self
            .resolve_workspace_target(
                params.path.as_deref(),
                params.repository_id.as_deref(),
                resolve_mode,
            )?;
        info!(
            repository_id = %workspace.repository_id,
            root = %workspace.root.display(),
            set_default,
            resolve_mode = ?resolve_mode,
            requested_path = params.path.as_deref().unwrap_or(""),
            requested_repository_id = params.repository_id.as_deref().unwrap_or(""),
            "workspace prepare started"
        );
        let mut task_guard = match self.try_start_repository_runtime_task(
            &workspace,
            RuntimeTaskKind::WorkspacePrepare,
            "workspace_prepare",
            Some(format!("prepare {}", workspace.root.display())),
        ) {
            Ok(task_guard) => task_guard,
            Err(active_tasks) => {
                warn!(
                    repository_id = %workspace.repository_id,
                    root = %workspace.root.display(),
                    active_tasks = active_tasks.len(),
                    duration_ms = started_at.elapsed().as_millis() as u64,
                    "workspace prepare rejected because runtime work is active"
                );
                return Err(Self::invalid_params(
                    "repository already has active runtime work",
                    Some(json!({
                        "repository_id": workspace.repository_id,
                        "active_tasks": active_tasks,
                    })),
                ));
            }
        };
        Self::notify_progress(&meta, &client, 0.0, 4.0, "resolve target").await;

        Self::notify_progress(&meta, &client, 1.0, 4.0, "initialize storage").await;
        let prepared_storage_result = match Self::run_blocking_task("workspace_prepare", {
            let workspace = workspace.clone();
            move || -> FriggResult<WorkspaceStorageSummary> {
                let db_path = ensure_provenance_db_parent_dir(&workspace.root)?;
                let storage = Storage::new(&db_path);
                storage.initialize()?;
                Ok(FriggMcpServer::workspace_storage_summary(&workspace))
            }
        })
        .await
        {
            Ok(result) => result,
            Err(error) => {
                task_guard.finish(RuntimeTaskStatus::Failed, Some(error.message.to_string()));
                return Err(error);
            }
        };
        let prepared_storage = prepared_storage_result.map_err(|err| {
            let error_message = err.to_string();
            warn!(
                repository_id = %workspace.repository_id,
                root = %workspace.root.display(),
                duration_ms = started_at.elapsed().as_millis() as u64,
                error = %error_message,
                "workspace prepare failed during storage initialization"
            );
            task_guard.finish(RuntimeTaskStatus::Failed, Some(error_message));
            Self::map_frigg_error(err)
        })?;

        Self::notify_progress(&meta, &client, 2.0, 4.0, "validate storage").await;
        self.runtime_state
            .validated_manifest_candidate_cache
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .invalidate_root(&workspace.root);
        self.invalidate_workspace_index_runtime_caches(&workspace, true);

        Self::notify_progress(&meta, &client, 3.0, 4.0, "activate watcher lease").await;
        self.adopt_workspace(&workspace, set_default)
            .inspect_err(|error| {
                warn!(
                    repository_id = %workspace.repository_id,
                    root = %workspace.root.display(),
                    duration_ms = started_at.elapsed().as_millis() as u64,
                    error = %error.message,
                    "workspace prepare failed while adopting workspace"
                );
                task_guard.finish(RuntimeTaskStatus::Failed, Some(error.message.to_string()));
            })?;
        task_guard.finish(RuntimeTaskStatus::Succeeded, None);
        self.maybe_spawn_workspace_runtime_prewarm(&workspace);
        let _ = self.maybe_spawn_workspace_precise_generation_for_paths(&workspace, &[], &[]);

        let mut repository = self.public_repository_summary(&workspace);
        repository.storage = None;
        let response = WorkspacePrepareResponse {
            repository,
            resolved_from,
            resolution,
            session_default: self.current_repository_id().as_deref()
                == Some(workspace.repository_id.as_str()),
            storage: prepared_storage,
        };
        info!(
            repository_id = %response.repository.repository_id,
            root = %response.repository.root_path,
            session_default = response.session_default,
            resolution = ?response.resolution,
            storage_db_path = %response.storage.db_path,
            storage_index_state = ?response.storage.index_state,
            duration_ms = started_at.elapsed().as_millis() as u64,
            "workspace prepare completed"
        );
        Self::notify_progress(&meta, &client, 4.0, 4.0, "finalize").await;

        let finalization = self.tool_execution_finalization(
            json!({
                "repository_id": response.repository.repository_id.clone(),
                "resolved_from": response.resolved_from,
                "resolution": response.resolution,
                "session_default": response.session_default,
                "storage": {
                    "db_path": response.storage.db_path.clone(),
                    "exists": response.storage.exists,
                    "initialized": response.storage.initialized,
                    "index_state": response.storage.index_state,
                },
            }),
            Some(FriggMcpServer::provenance_normalized_workload_metadata(
                "workspace_prepare",
                std::slice::from_ref(&response.repository.repository_id),
                WorkloadPrecisionMode::Exact,
                None,
                None,
                None,
            )),
        );
        let result = Ok(Json(response));
        let provenance_result = self
            .record_provenance_blocking(
                "workspace_prepare",
                None,
                json!({
                    "path": params.path.as_deref().map(Self::bounded_text),
                    "repository_id": params.repository_id,
                    "set_default": params.set_default,
                    "resolve_mode": params.resolve_mode,
                    "confirm": params.confirm,
                }),
                finalization.source_refs,
                &result,
            )
            .await;
        self.finalize_with_provenance_timed(
            "workspace_prepare",
            started_at,
            result,
            provenance_result,
            None,
        )
    }

    fn capped_workspace_index_paths(paths: &[String]) -> (Vec<String>, bool) {
        let truncated = paths.len() > Self::WORKSPACE_INDEX_RESPONSE_PATH_LIMIT;
        (
            paths
                .iter()
                .take(Self::WORKSPACE_INDEX_RESPONSE_PATH_LIMIT)
                .cloned()
                .collect(),
            truncated,
        )
    }

    /// Refresh index / precise generation for an adopted repository; confirmation-gated maintenance.
    #[tool(
        name = "workspace_index",
        description = "Refresh Frigg index state for a repository and adopt it; requires confirmation.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = false
        )
    )]
    pub async fn workspace_index(
        &self,
        meta: RequestMetaObject,
        client: Peer<RoleServer>,
        params: Parameters<WorkspaceIndexParams>,
    ) -> Result<Json<WorkspaceIndexResponse>, ErrorData> {
        let params = params.0;
        Self::require_confirm("workspace_index", params.confirm)?;
        let set_default = params.set_default.unwrap_or(true);
        let resolve_mode = params.resolve_mode.unwrap_or(WorkspaceResolveMode::GitRoot);
        let started_at = Instant::now();
        let (workspace, resolved_from, resolution, _resolution_guard) = self
            .resolve_workspace_target(
                params.path.as_deref(),
                params.repository_id.as_deref(),
                resolve_mode,
            )?;
        info!(
            repository_id = %workspace.repository_id,
            root = %workspace.root.display(),
            set_default,
            resolve_mode = ?resolve_mode,
            requested_path = params.path.as_deref().unwrap_or(""),
            requested_repository_id = params.repository_id.as_deref().unwrap_or(""),
            "workspace index started"
        );
        let mut task_guard = match self.try_start_repository_runtime_task(
            &workspace,
            RuntimeTaskKind::WorkspaceIndex,
            "workspace_index",
            Some(format!("index {}", workspace.root.display())),
        ) {
            Ok(task_guard) => task_guard,
            Err(active_tasks) => {
                warn!(
                    repository_id = %workspace.repository_id,
                    root = %workspace.root.display(),
                    active_tasks = active_tasks.len(),
                    duration_ms = started_at.elapsed().as_millis() as u64,
                    "workspace index rejected because runtime work is active"
                );
                return Err(Self::invalid_params(
                    "repository already has active runtime work",
                    Some(json!({
                        "repository_id": workspace.repository_id,
                        "active_tasks": active_tasks,
                    })),
                ));
            }
        };
        Self::notify_progress(&meta, &client, 0.0, 4.0, "resolve target").await;
        Self::notify_progress(&meta, &client, 1.0, 4.0, "index refresh").await;
        let semantic_runtime = self.config.semantic_runtime.clone();
        let credentials = self.semantic_credentials();
        let index_result = match Self::run_blocking_task("workspace_index", {
            let workspace = workspace.clone();
            move || -> Result<crate::indexer::IndexSummary, String> {
                let db_path = ensure_provenance_db_parent_dir(&workspace.root)
                    .map_err(|err| err.to_string())?;
                index_repository_with_runtime_config(
                    &workspace.runtime_repository_id,
                    &workspace.root,
                    &db_path,
                    IndexMode::ChangedOnly,
                    &semantic_runtime,
                    &credentials,
                )
                .map_err(|err| err.to_string())
            }
        })
        .await
        {
            Ok(result) => result,
            Err(error) => {
                task_guard.finish(RuntimeTaskStatus::Failed, Some(error.message.to_string()));
                return Err(error);
            }
        };
        self.invalidate_workspace_index_runtime_caches(&workspace, true);
        let index_summary = index_result.map_err(|err| {
            warn!(
                repository_id = %workspace.repository_id,
                root = %workspace.root.display(),
                duration_ms = started_at.elapsed().as_millis() as u64,
                error = %err,
                "workspace index failed during index refresh"
            );
            task_guard.finish(RuntimeTaskStatus::Failed, Some(err.clone()));
            Self::internal(
                err,
                Some(json!({ "repository_id": workspace.repository_id })),
            )
        })?;

        Self::notify_progress(&meta, &client, 2.0, 4.0, "invalidate caches").await;

        Self::notify_progress(&meta, &client, 3.0, 4.0, "finalize").await;
        self.adopt_workspace(&workspace, set_default)
            .inspect_err(|error| {
                warn!(
                    repository_id = %workspace.repository_id,
                    root = %workspace.root.display(),
                    duration_ms = started_at.elapsed().as_millis() as u64,
                    error = %error.message,
                    "workspace index failed while adopting workspace"
                );
                task_guard.finish(RuntimeTaskStatus::Failed, Some(error.message.to_string()));
            })?;
        let precise_generation_action = self.maybe_spawn_workspace_precise_generation_for_paths(
            &workspace,
            &index_summary.changed_paths,
            &index_summary.deleted_paths,
        );
        let precise = self
            .workspace_precise_summary_for_workspace(&workspace, Some(precise_generation_action));
        let precise_lifecycle = self.workspace_precise_lifecycle_summary(
            &workspace,
            precise_generation_action,
            &precise,
            false,
            false,
        );
        let mut repository = self.public_repository_summary(&workspace);
        let storage = repository
            .storage
            .clone()
            .unwrap_or_else(|| Self::workspace_storage_summary(&workspace));
        repository.storage = None;
        let (changed_paths, changed_paths_truncated) =
            Self::capped_workspace_index_paths(&index_summary.changed_paths);
        let (deleted_paths, deleted_paths_truncated) =
            Self::capped_workspace_index_paths(&index_summary.deleted_paths);
        let mut response = WorkspaceIndexResponse {
            repository,
            resolved_from,
            resolution,
            session_default: self.current_repository_id().as_deref()
                == Some(workspace.repository_id.as_str()),
            storage,
            snapshot_id: index_summary.snapshot_id.clone(),
            files_scanned: index_summary.files_scanned,
            files_changed: index_summary.files_changed,
            files_deleted: index_summary.files_deleted,
            diagnostics_count: index_summary.diagnostics.total_count(),
            changed_paths,
            deleted_paths,
            paths_truncated: changed_paths_truncated || deleted_paths_truncated,
            precise_lifecycle,
        };
        if params.wait_for_precise.unwrap_or(true) {
            let repository_id = response.repository.repository_id.clone();
            let completed = self
                .wait_for_repository_precise_generation(&repository_id, Duration::from_secs(30))
                .await;
            if let Some(workspace) = self.workspace_by_repository_id(&repository_id) {
                let generation_action = response.precise_lifecycle.generation_action;
                let precise = self
                    .workspace_precise_summary_for_workspace(&workspace, Some(generation_action));
                let mut repository = self.public_repository_summary(&workspace);
                let storage = repository
                    .storage
                    .clone()
                    .unwrap_or_else(|| Self::workspace_storage_summary(&workspace));
                repository.storage = None;
                response.repository = repository;
                response.storage = storage;
                response.precise_lifecycle = self.workspace_precise_lifecycle_summary(
                    &workspace,
                    generation_action,
                    &precise,
                    true,
                    !completed,
                );
            }
        }
        info!(
            repository_id = %response.repository.repository_id,
            root = %response.repository.root_path,
            resolution = ?response.resolution,
            session_default = response.session_default,
            snapshot_id = %response.snapshot_id,
            files_scanned = response.files_scanned,
            files_changed = response.files_changed,
            files_deleted = response.files_deleted,
            diagnostics_count = response.diagnostics_count,
            precise_phase = ?response.precise_lifecycle.phase,
            duration_ms = started_at.elapsed().as_millis() as u64,
            "workspace index completed"
        );
        task_guard.finish(RuntimeTaskStatus::Succeeded, None);
        Self::notify_progress(&meta, &client, 4.0, 4.0, "done").await;

        let finalization = self.tool_execution_finalization(
            json!({
                "repository_id": response.repository.repository_id.clone(),
                "snapshot_id": response.snapshot_id,
                "files_scanned": response.files_scanned,
                "files_changed": response.files_changed,
                "files_deleted": response.files_deleted,
                "diagnostics_count": response.diagnostics_count,
                "changed_paths": response.changed_paths,
                "deleted_paths": response.deleted_paths,
                "paths_truncated": response.paths_truncated,
                "session_default": response.session_default,
                "precise_lifecycle": {
                    "phase": response.precise_lifecycle.phase,
                    "waited_for_completion": response.precise_lifecycle.waited_for_completion,
                    "generation_action": response.precise_lifecycle.generation_action,
                },
            }),
            Some(FriggMcpServer::provenance_normalized_workload_metadata(
                "workspace_index",
                std::slice::from_ref(&response.repository.repository_id),
                WorkloadPrecisionMode::Exact,
                None,
                None,
                None,
            )),
        );
        let result = Ok(Json(response));
        let provenance_result = self
            .record_provenance_blocking(
                "workspace_index",
                None,
                json!({
                    "path": params.path.as_deref().map(Self::bounded_text),
                    "repository_id": params.repository_id,
                    "set_default": params.set_default,
                    "resolve_mode": params.resolve_mode,
                    "confirm": params.confirm,
                    "wait_for_precise": params.wait_for_precise,
                }),
                finalization.source_refs,
                &result,
            )
            .await;
        self.finalize_with_provenance_timed(
            "workspace_index",
            started_at,
            result,
            provenance_result,
            None,
        )
    }

    /// Lightweight session default + adopted repositories + runtime tasks (no deep freshness gate).
    #[tool(
        name = "workspace_current",
        description = "Inspect the session default, adopted repositories, and runtime tasks without computing detailed index diagnostics.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true
        )
    )]
    pub async fn workspace_current(
        &self,
        params: Parameters<WorkspaceCurrentParams>,
    ) -> Result<Json<WorkspaceCurrentResponse>, ErrorData> {
        let _params = params.0;
        let execution_context = self.read_only_tool_execution_context("workspace_current", None);
        let current_workspace = self.current_workspace();
        let current_repository = current_workspace
            .as_ref()
            .map(|workspace| self.public_repository_summary(workspace));
        let repositories = self
            .attached_workspaces()
            .into_iter()
            .map(|workspace| self.public_repository_summary(&workspace))
            .collect::<Vec<_>>();
        let runtime = self.runtime_status_summary();
        let response = WorkspaceCurrentResponse {
            repository: current_repository,
            session_default: current_workspace.is_some(),
            repositories,
            precise: None,
            precise_ingest: None,
            runtime: Some(runtime),
        };
        let repository_ids = response
            .repositories
            .iter()
            .map(|repository| repository.repository_id.clone())
            .collect::<Vec<_>>();
        let source_refs = json!({
            "repository_id": response
                .repository
                .as_ref()
                .map(|repository| repository.repository_id.clone()),
            "repository_ids": repository_ids,
            "runtime_profile": response
                .runtime
                .as_ref()
                .map(|runtime| runtime.profile.as_str().to_owned()),
            "watch_active": response.runtime.as_ref().map(|runtime| runtime.watch_active),
            "active_task_count": response
                .runtime
                .as_ref()
                .map(|runtime| runtime.active_tasks.len()),
            "recent_task_count": response
                .runtime
                .as_ref()
                .map(|runtime| runtime.recent_tasks.len()),
        });
        let normalized_workload =
            execution_context.normalized_workload(&repository_ids, WorkloadPrecisionMode::Exact);
        let finalization = self.tool_execution_finalization(source_refs, Some(normalized_workload));
        let result = Ok(Json(response));
        let provenance_result = self
            .record_provenance_blocking_with_metadata(
                "workspace_current",
                None,
                json!({}),
                finalization.source_refs,
                finalization.normalized_workload,
                &result,
            )
            .await;
        self.finalize_read_only_tool(&execution_context, result, provenance_result)
    }

    /// Bounded repository-relative file/window read; presentation mode selects text/JSON/citation.
    /// Auto-adopts when a single sensible repository is available; scope is path under that root.
    #[tool(
        name = "read_file",
        description = "Read current source at a known path/line window. After a search hit, prefer read_match for revision-bound proof. Text/JSON/citation modes.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true
        )
    )]
    pub async fn read_file(
        &self,
        params: Parameters<ReadFileParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let params = params.0;
        let response = self.read_file_impl(params.clone()).await?;
        self.present_read_file_result(&params, response)
    }

    /// Proof-handle read: revises source via `result_handle` + `match_id`; fails closed on stale anchors.
    #[tool(
        name = "read_match",
        description = "Read revision-bound source by result_handle and match_id. Stale or unverifiable source returns RESOURCE_NOT_FOUND/STALE_PROOF_ANCHOR.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true
        )
    )]
    pub async fn read_match(
        &self,
        params: Parameters<ReadMatchParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let params = params.0;
        let response = self.read_match_impl(params.clone()).await?;
        self.present_read_match_result(&params, response)
    }

    /// In-file probe/refine/zoom over one adopted path; paged completeness for probe/refine only.
    #[tool(
        name = "explore",
        output_schema = rmcp::handler::server::tool::schema_for_type::<ExploreResponse>(),
        description = "Probe/refine/zoom inside one repository file. Paged probe/refine rows expose completeness and continuation; use search tools for discovery.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true
        )
    )]
    pub async fn explore(
        &self,
        params: Parameters<ExploreParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let params = params.0;
        let response = self.explore_impl(params.clone()).await?;
        self.present_explore_result(&params, response)
    }

    /// Exact lexical search (literal default) under adopted scope; completeness + v2 continuation.
    #[tool(
        name = "search_text",
        description = "Find exact text (literal default); scope with glob/path_regex. Follow a hit with read_match. Pages expose completeness and continuation.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true
        )
    )]
    pub async fn search_text(
        &self,
        params: Parameters<SearchTextParams>,
    ) -> Result<Json<SearchTextResponse>, ErrorData> {
        self.search_text_impl(params.0).await
    }

    /// Ranked discovery pivot only: incomplete by contract; never paginate—confirm with exact tools.
    #[tool(
        name = "search_hybrid",
        description = "Discovery pivots for broad questions. Ranked results are incomplete and non-exhaustive; never use a continuation. Confirm with exact search.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true
        )
    )]
    pub async fn search_hybrid(
        &self,
        params: Parameters<SearchHybridParams>,
    ) -> Result<Json<SearchHybridResponse>, ErrorData> {
        self.search_hybrid_impl(params.0).await
    }

    /// Known-name symbol lookup over the adopted index; completeness + continuation for exhaustive pages.
    #[tool(
        name = "search_symbol",
        description = "Find named APIs/types/functions. Copy target_ref into navigation or use read_match for proof. Pages expose completeness and continuation.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true
        )
    )]
    pub async fn search_symbol(
        &self,
        params: Parameters<SearchSymbolParams>,
    ) -> Result<Json<SearchSymbolResponse>, ErrorData> {
        self.search_symbol_impl(params.0).await
    }

    /// Concurrent multi-hypothesis probes (text/symbol/hybrid) with per-probe and aggregate completeness.
    #[tool(
        name = "search_batch",
        description = "Run 2-8 text/symbol/hybrid probes concurrently. Per-probe and aggregate completeness expose caps and continuation.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true
        )
    )]
    pub async fn search_batch(
        &self,
        params: Parameters<SearchBatchParams>,
    ) -> Result<Json<SearchBatchResponse>, ErrorData> {
        self.search_batch_impl(params.0).await
    }

    /// Definitions and usages for a symbol/cursor/`target`; navigation precise or heuristic with completeness.
    #[tool(
        name = "find_references",
        description = "Find definition and usage rows for a symbol or cursor location. Pages expose active-mode completeness and continuation.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true
        )
    )]
    pub async fn find_references(
        &self,
        params: Parameters<FindReferencesParams>,
    ) -> Result<Json<FindReferencesResponse>, ErrorData> {
        self.find_references_impl(params.0).await
    }

    /// Default definition route (prefer `symbol=`); precise-first with heuristic fallback and completeness.
    #[tool(
        name = "go_to_definition",
        description = "Default agent route for definitions. Prefer symbol=. Pages expose active-mode completeness and continuation.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true
        )
    )]
    pub async fn go_to_definition(
        &self,
        params: Parameters<GoToDefinitionParams>,
    ) -> Result<Json<GoToDefinitionResponse>, ErrorData> {
        self.go_to_definition_impl(params.0).await
    }

    /// Declaration sites when distinct from definition; same adoption/`target` contract as navigation peers.
    #[tool(
        name = "find_declarations",
        description = "Secondary to go_to_definition when declaration vs definition matters. Pages expose active-mode completeness and continuation.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true
        )
    )]
    pub async fn find_declarations(
        &self,
        params: Parameters<FindDeclarationsParams>,
    ) -> Result<Json<FindDeclarationsResponse>, ErrorData> {
        self.find_declarations_impl(params.0).await
    }

    /// Trait/interface implementors (not ordinary struct fields); navigation mode + completeness.
    #[tool(
        name = "find_implementations",
        description = "Find implementations for traits/interfaces, not ordinary structs. Pages expose active-mode completeness and continuation.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true
        )
    )]
    pub async fn find_implementations(
        &self,
        params: Parameters<FindImplementationsParams>,
    ) -> Result<Json<FindImplementationsResponse>, ErrorData> {
        self.find_implementations_impl(params.0).await
    }

    /// Caller edges for a callable symbol/cursor/`target`; confirm provisional/heuristic edges in proof flows.
    #[tool(
        name = "incoming_calls",
        description = "Who calls this? Find callers for a callable symbol or cursor location. Pages expose active-mode completeness and continuation.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true
        )
    )]
    pub async fn incoming_calls(
        &self,
        params: Parameters<IncomingCallsParams>,
    ) -> Result<Json<IncomingCallsResponse>, ErrorData> {
        self.incoming_calls_impl(params.0).await
    }

    /// Callee edges for a callable; provisional edges need confirmation—pages carry active-mode completeness.
    #[tool(
        name = "outgoing_calls",
        description = "Find callees for a callable symbol or cursor location. Pages expose active-mode completeness and continuation; confirm provisional edges.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true
        )
    )]
    pub async fn outgoing_calls(
        &self,
        params: Parameters<OutgoingCallsParams>,
    ) -> Result<Json<OutgoingCallsResponse>, ErrorData> {
        self.outgoing_calls_impl(params.0).await
    }

    /// Per-file outline under adopted scope; completeness + continuation (prefer `search_symbol` for known names).
    #[tool(
        name = "document_symbols",
        description = "File outline for one supported source file. Pages expose completeness and canonical continuation; known name: use search_symbol.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true
        )
    )]
    pub async fn document_symbols(
        &self,
        params: Parameters<DocumentSymbolsParams>,
    ) -> Result<Json<DocumentSymbolsResponse>, ErrorData> {
        self.document_symbols_impl(params.0).await
    }

    /// Tree-sitter focus/ancestors/children at a source location; bounded child collections report completeness.
    #[tool(
        name = "inspect_syntax_tree",
        description = "Return AST focus, ancestors, and children around a source location. Bounded ancestor/child collections expose completeness.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true
        )
    )]
    pub async fn inspect_syntax_tree(
        &self,
        params: Parameters<InspectSyntaxTreeParams>,
    ) -> Result<Json<InspectSyntaxTreeResponse>, ErrorData> {
        self.inspect_syntax_tree_impl(params.0).await
    }

    /// Bounded Tree-sitter query across adopted files; deterministic replay + completeness/continuation.
    #[tool(
        name = "search_structural",
        description = "Run a bounded Tree-sitter query. Paged structural rows expose completeness and canonical continuation.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true
        )
    )]
    pub async fn search_structural(
        &self,
        params: Parameters<SearchStructuralParams>,
    ) -> Result<Json<SearchStructuralResponse>, ErrorData> {
        self.search_structural_impl(params.0).await
    }

    /// Fail-closed impact bundle (sections + proof handles); test mentions opt-in; navigation stays authoritative.
    #[tool(
        name = "impact_bundle",
        description = "Fail-closed impact planning with section completeness and proof. Test mentions are opt-in; navigation remains authoritative.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true
        )
    )]
    pub async fn impact_bundle(
        &self,
        params: Parameters<ImpactBundleParams>,
    ) -> Result<Json<ImpactBundleResponse>, ErrorData> {
        self.impact_bundle_impl(params.0).await
    }
}

impl FriggMcpServer {
    /// The tools of this server's profile. All sessions of a process share them.
    fn tool_router(&self) -> &ToolRouter<Self> {
        self.tool_router.get_or_init(|| {
            Self::with_optional_playbook_tools(
                Self::filtered_tool_router(self.tool_surface_profile),
                self.tool_surface_profile,
            )
        })
    }

    fn with_optional_playbook_tools(
        router: ToolRouter<Self>,
        profile: ToolSurfaceProfile,
    ) -> ToolRouter<Self> {
        #[cfg(feature = "playbook")]
        {
            let mut router = router;
            if profile == ToolSurfaceProfile::Extended {
                router.merge(Self::playbook_tool_router());
            }
            router
        }
        #[cfg(not(feature = "playbook"))]
        {
            let _ = profile;
            router
        }
    }
}

#[cfg(feature = "playbook")]
#[tool_router(router = playbook_tool_router, vis = "pub(super)")]
impl FriggMcpServer {
    /// Extended-surface only: execute a deep-search playbook and emit a replayable trace artifact.
    #[tool(
        name = "playbook_run",
        description = "Run a trace-oriented playbook and return the resulting trace artifact.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true
        )
    )]
    pub async fn playbook_run(
        &self,
        params: Parameters<PlaybookRunParams>,
    ) -> Result<Json<PlaybookRunResponse>, ErrorData> {
        self.playbook_run_impl(params.0.into()).await
    }

    /// Extended-surface only: re-run a playbook and diff against an expected trace artifact.
    #[tool(
        name = "playbook_replay",
        description = "Replay a playbook against an expected trace artifact and report whether it still matches.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true
        )
    )]
    pub async fn playbook_replay(
        &self,
        params: Parameters<PlaybookReplayParams>,
    ) -> Result<Json<PlaybookReplayResponse>, ErrorData> {
        self.playbook_replay_impl(params.0).await
    }

    /// Extended-surface only: build answer claims/citations from a stored deep-search trace.
    #[tool(
        name = "playbook_compose_citations",
        description = "Compose citation payloads from an existing playbook trace artifact.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true
        )
    )]
    pub async fn playbook_compose_citations(
        &self,
        params: Parameters<PlaybookComposeCitationsParams>,
    ) -> Result<Json<PlaybookComposeCitationsResponse>, ErrorData> {
        self.playbook_compose_citations_impl(params.0).await
    }
}

/// How long a client may keep the lists of tools, resources and prompts. They only change with the
/// Frigg version and its settings, so this bounds how long a client uses the lists of a server that
/// was replaced.
const LIST_TTL_MS: u64 = 5 * 60 * 1000;

/// Why a repository has no index that an answer can use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IndexGap {
    BeingWritten,
    /// Nobody asked for one, or the run failed.
    NotIndexed,
}

/// Whether a request stands alone. Over stdio, one process serves one client in every version. Over
/// HTTP, versions without `initialize` have no sessions.
fn has_no_session(context: &rmcp::service::RequestContext<rmcp::RoleServer>) -> bool {
    context
        .extensions
        .get::<axum::http::request::Parts>()
        .is_some()
        && context
            .protocol_version()
            .is_some_and(|version| !version.has_initialize())
}

#[tool_handler(router = self.tool_router())]
impl ServerHandler for FriggMcpServer {
    fn get_info(&self) -> ServerConfig {
        let tool_surface_profile = self.tool_surface_profile.as_str();
        let runtime_profile = self.runtime_state.runtime_profile.as_str();
        let tool_surface_note = if self.tool_surface_profile == ToolSurfaceProfile::Extended {
            format!(
                "The extended tool surface is enabled by default. Set `{TOOL_SURFACE_PROFILE_ENV}=core` to restrict the runtime to the stable core subset."
            )
        } else if cfg!(feature = "playbook") {
            format!(
                "The runtime is pinned to the restricted core tool surface. Set `{TOOL_SURFACE_PROFILE_ENV}=extended` to expose `explore` and compiled-in playbook tools."
            )
        } else {
            format!(
                "The runtime is pinned to the restricted core tool surface. Set `{TOOL_SURFACE_PROFILE_ENV}=extended` to expose `explore`."
            )
        };
        let playbook_guidance = if cfg!(feature = "playbook") {
            " Use playbook tools only for explicit trace workflows when those tools are present in the active profile."
        } else {
            ""
        };
        ServerConfig::new(
            ServerCapabilities::builder()
                .enable_prompts()
                .enable_resources()
                .enable_skills()
                .enable_tools()
                .build(),
        )
            .with_server_info(
                Implementation::new("frigg", env!("CARGO_PKG_VERSION"))
                    .with_title("Frigg MCP")
                    .with_description("Local-first code search + navigation MCP server"),
            )
            .with_instructions(agent_directive::mcp_instructions(&format!(
                "Runtime profile: `{runtime_profile}`. Tool surface: `{tool_surface_profile}`. Omit repository_id in normal single-repo work; call workspace for compact status or to open a repository by path. Clients without an MCP session share the open repositories, so pass repository_id when several are open. Detailed routing lives in `{SUPPORT_MATRIX_RESOURCE_URI}`, `{SEMANTIC_MODELS_RESOURCE_URI}`, `{TOOL_SURFACE_RESOURCE_URI}`, `{SHELL_REPLACEMENT_MAP_RESOURCE_URI}`, `{SHELL_GUIDANCE_RESOURCE_URI}`, optional local stats `{ROUTING_STATS_RESOURCE_URI}` (enable FRIGG_ROUTING_STATS=1), and prompt `{ROUTING_GUIDE_PROMPT_NAME}`.{playbook_guidance} {tool_surface_note}"
            )))
    }

    async fn discover(
        &self,
        _context: rmcp::service::RequestContext<rmcp::RoleServer>,
    ) -> Result<rmcp::model::DiscoverResult, ErrorData> {
        Ok(rmcp::model::DiscoverResult::from_server_info(
            self.supported_protocol_versions().into_owned(),
            self.get_info(),
        )
        .with_ttl_ms(LIST_TTL_MS)
        .with_cache_scope(CacheScope::Public))
    }

    async fn list_tools(
        &self,
        request: Option<rmcp::model::PaginatedRequestParams>,
        _context: rmcp::service::RequestContext<rmcp::RoleServer>,
    ) -> Result<rmcp::model::ListToolsResult, ErrorData> {
        reject_cursor(request.as_ref())?;
        Ok(
            rmcp::model::ListToolsResult::with_all_items(self.tool_router().list_all())
                .with_ttl_ms(LIST_TTL_MS)
                .with_cache_scope(CacheScope::Public),
        )
    }

    async fn call_tool(
        &self,
        request: rmcp::model::CallToolRequestParams,
        context: rmcp::service::RequestContext<rmcp::RoleServer>,
    ) -> Result<rmcp::model::CallToolResponse, ErrorData> {
        let has_initialize = context
            .protocol_version()
            .is_none_or(|version| version.has_initialize());
        let tool = request.name.clone();
        // The workspace tools can index in the middle, so they look at the files each time.
        let indexes = tool.starts_with("workspace");
        let result = async {
            let server = if has_no_session(&context) {
                self.without_session()
            } else {
                self.clone()
            };
            let server = &server.recording_uses();
            if let Some(call) = &server.session_state.call
                && request.name != "workspace"
            {
                server.use_repository_of_path(call, request.arguments.as_ref())?;
            }
            let cancelled = context.ct.clone();
            tokio::select! {
                result = server
                    .tool_router()
                    .call(ToolCallContext::new(server, request, context)) => result,
                // Nobody waits for the answer. Dropping the call stops its search.
                () = cancelled.cancelled() => {
                    Err(Self::internal("the request was cancelled", None))
                }
            }
        };
        let result = async {
            if indexes {
                result.await
            } else {
                crate::manifest_validation::sharing_file_checks(result).await
            }
        };
        // A panic would end the task that sends the answer, and the client would wait in vain.
        // Unwinding has released what the call held, like after an error.
        let mut result = std::pin::pin!(result);
        let result = std::future::poll_fn(|context| {
            catch_unwind(AssertUnwindSafe(|| result.as_mut().poll(context))).unwrap_or_else(
                |panic| {
                    let text = panic.downcast_ref::<String>().map(String::as_str);
                    let text = text.or_else(|| panic.downcast_ref().copied());
                    let text = Self::bounded_text(text.unwrap_or("unknown reason"));
                    Poll::Ready(Err(Self::internal(
                        format!("{tool} panicked: {text}"),
                        Some(json!({ "operation": tool })),
                    )))
                },
            )
        });
        result.await.map_err(|mut error| {
            // This code left the protocol with `initialize`. rmcp replaces it for all other methods.
            if !has_initialize && error.code == ErrorCode::RESOURCE_NOT_FOUND {
                error.code = ErrorCode::INVALID_PARAMS;
            }
            error
        })
    }

    async fn on_initialized(&self, _context: rmcp::service::NotificationContext<rmcp::RoleServer>) {
    }

    async fn on_roots_list_changed(
        &self,
        _context: rmcp::service::NotificationContext<rmcp::RoleServer>,
    ) {
    }

    async fn list_resources(
        &self,
        _request: Option<rmcp::model::PaginatedRequestParams>,
        _context: rmcp::service::RequestContext<rmcp::RoleServer>,
    ) -> Result<rmcp::model::ListResourcesResult, ErrorData> {
        Ok(
            rmcp::model::ListResourcesResult::with_all_items(policy_resources())
                .with_ttl_ms(LIST_TTL_MS)
                .with_cache_scope(CacheScope::Public),
        )
    }

    async fn read_resource(
        &self,
        request: rmcp::model::ReadResourceRequestParams,
        _context: rmcp::service::RequestContext<rmcp::RoleServer>,
    ) -> Result<ReadResourceResponse, ErrorData> {
        // The statistics change with every call, unlike everything else here.
        let ttl_ms = match request.uri.as_str() {
            ROUTING_STATS_RESOURCE_URI => 0,
            _ => LIST_TTL_MS,
        };
        read_policy_resource(&request.uri, self.tool_surface_profile)
            .or_else(|| read_skill_file(&request.uri))
            .map(|resource| {
                resource
                    .with_ttl_ms(ttl_ms)
                    .with_cache_scope(CacheScope::Public)
                    .into()
            })
            .ok_or_else(|| {
                Self::resource_not_found(
                    format!("unknown resource `{}`", request.uri),
                    Some(json!({ "uri": request.uri })),
                )
            })
    }

    async fn list_skills(
        &self,
        request: Option<rmcp::model::PaginatedRequestParams>,
        _context: rmcp::service::RequestContext<rmcp::RoleServer>,
    ) -> Result<rmcp::model::ListSkillsResult, ErrorData> {
        reject_cursor(request.as_ref())?;
        Ok(
            rmcp::model::ListSkillsResult::with_all_items(vec![skill().clone()])
                .with_ttl_ms(LIST_TTL_MS)
                .with_cache_scope(CacheScope::Public),
        )
    }

    async fn get_skill(
        &self,
        request: rmcp::model::GetSkillRequestParams,
        _context: rmcp::service::RequestContext<rmcp::RoleServer>,
    ) -> Result<rmcp::model::GetSkillResult, ErrorData> {
        if request.uri != skill().uri {
            return Err(Self::invalid_params(
                format!("unknown skill `{}`", request.uri),
                Some(json!({ "uri": request.uri })),
            ));
        }
        Ok(rmcp::model::GetSkillResult::new(skill().clone())
            .with_ttl_ms(LIST_TTL_MS)
            .with_cache_scope(CacheScope::Public))
    }

    async fn list_prompts(
        &self,
        _request: Option<rmcp::model::PaginatedRequestParams>,
        _context: rmcp::service::RequestContext<rmcp::RoleServer>,
    ) -> Result<rmcp::model::ListPromptsResult, ErrorData> {
        Ok(
            rmcp::model::ListPromptsResult::with_all_items(guidance_prompts())
                .with_ttl_ms(LIST_TTL_MS)
                .with_cache_scope(CacheScope::Public),
        )
    }

    async fn get_prompt(
        &self,
        request: rmcp::model::GetPromptRequestParams,
        _context: rmcp::service::RequestContext<rmcp::RoleServer>,
    ) -> Result<GetPromptResponse, ErrorData> {
        read_guidance_prompt(
            &request.name,
            request.arguments.as_ref(),
            self.tool_surface_profile,
        )
        .map(Into::into)
        .ok_or_else(|| {
            Self::invalid_params(
                format!("unknown prompt `{}`", request.name),
                Some(json!({ "name": request.name })),
            )
        })
    }
}

#[cfg(test)]
mod runtime_gate_tests;
