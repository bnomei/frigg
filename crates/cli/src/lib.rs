//! Local code search and navigation for the Frigg CLI and MCP server.
//!
//! The [`indexer`] stores repository snapshots in SQLite. [`searcher`] ranks evidence from
//! those snapshots and live files, while [`graph`] links declarations to their uses. [`mcp`]
//! owns client sessions and [`watch`] schedules refreshes for attached repositories.

pub mod agent_directive;
pub mod context_efficiency;
pub mod domain;
pub mod embeddings;
pub mod graph;
#[cfg(all(target_os = "linux", target_env = "gnu"))]
#[doc(hidden)]
pub mod heap_trim;
#[doc(hidden)]
pub mod human_output;
pub mod indexer;
pub(crate) mod language_support;
pub(crate) mod languages;
mod manifest_validation;
pub mod mcp;
pub(crate) mod path_class;
pub mod searcher;
pub mod settings;
pub mod storage;
pub mod test_support;
pub(crate) mod text_sanitization;
pub mod watch;
pub(crate) mod workspace_file;
pub(crate) mod workspace_ignores;
