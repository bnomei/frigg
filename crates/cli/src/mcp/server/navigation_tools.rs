//! MCP navigation tools and impact bundles share target resolution, caches, and resource budgets.

use super::*;
use crate::domain::WorkloadFallbackReason;
use crate::domain::model::ReferenceMatchKind;
use crate::mcp::types::NavigationMode;

mod call_hierarchy;
mod impact_bundle;
mod location;
mod references;

// Colocated tests can have a runtime path class. Use the same boundary for references
// and the separate literal test search in an impact report.
const TEST_MENTION_PATH_REGEX: &str = concat!(
    r"(?:^|/)(?:tests?|__tests__|tests[-_][^/]+)/",
    r"|(?:^|/)src/androidTest/",
    r"|(?:^|[/_])tests?\.(?:go|blood|goose|rs|py)$",
    r"|(?:^|/)test_[^/]+\.py$",
    r"|\.(?:test|spec)\.[cm]?[jt]sx?$",
);
