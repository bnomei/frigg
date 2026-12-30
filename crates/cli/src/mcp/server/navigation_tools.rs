//! MCP navigation tools and impact bundles share target resolution, caches, and resource budgets.

use super::*;
use crate::domain::WorkloadFallbackReason;
use crate::domain::model::ReferenceMatchKind;
use crate::mcp::types::NavigationMode;

mod call_hierarchy;
mod impact_bundle;
mod location;
mod references;
