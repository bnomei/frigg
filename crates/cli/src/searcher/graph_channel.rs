//! Hybrid ranking expands lexical seeds through stored path relations or an on-demand
//! `SymbolGraph`. These hits are ranking evidence, not MCP definition or caller resolution.

use super::*;

use super::projection_service::ProjectedGraphContext;

#[path = "graph_channel/internal.rs"]
mod internal;

pub(in crate::searcher) use internal::*;
