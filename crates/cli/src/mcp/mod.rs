//! MCP server, wire contracts, and tool profiles shared by stdio and streamable HTTP.
//! The Rust API includes handlers for internal workflows. Only tools in the active
//! profile's manifest are available through `tools/list` and `tools/call`.

pub mod advanced;
mod explorer;
mod guidance;
pub mod routing_stats;
mod server;
mod server_cache;
mod server_state;
mod skill;
pub mod tool_surface;
pub mod types;
pub(crate) mod workspace_registry;

pub use advanced::deep_search::{
    DeepSearchCitation, DeepSearchCitationPayload, DeepSearchClaim, DeepSearchFileSpan,
    DeepSearchHarness, DeepSearchPlaybook, DeepSearchPlaybookStep, DeepSearchReplayCheck,
    DeepSearchTraceArtifact, DeepSearchTraceOutcome, DeepSearchTraceStep,
};
pub use server::{
    FriggMcpServer, FriggMcpService, PreciseGenerationRun, PreciseGraphBenchmarkSummary,
    SymbolCorpusBenchmarkSummary, ToolCallDisplayEvent, ToolCallDisplaySink, ToolCallDisplayStatus,
    benchmark_build_symbol_corpora, benchmark_build_symbol_corpora_for_server,
    benchmark_precise_graph_for_server,
};
pub(crate) use server::{
    search_work_cancellation_token, search_work_should_stop, with_search_work_cancellation,
};
pub(crate) use server_cache::ByteLruCache;
pub use server_state::{RuntimeTaskGuard, RuntimeTaskRegistry};
pub(crate) use server_state::{string_vec_map_bytes, symbol_vec_bytes};
/// Embedded `frigg-first-code-search` files shared by the server and `frigg adopt`.
pub use skill::FILES as SKILL_FILES;
