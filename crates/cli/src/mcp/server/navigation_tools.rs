//! MCP navigation tools and impact bundles share target resolution, caches, and resource budgets.

use super::*;
use crate::domain::WorkloadFallbackReason;
use crate::domain::model::ReferenceMatchKind;
use crate::mcp::types::NavigationMode;
use std::sync::LazyLock;

mod call_hierarchy;
mod impact_bundle;
mod location;
mod references;

// Colocated tests can have a runtime path class. Use the same boundary for references
// and the separate literal test search in an impact report.
static TEST_MENTION_PATH: LazyLock<regex::Regex> = LazyLock::new(|| {
    let roots = [
        r"(?:^|/)(?:tests?|__tests__|tests[-_][^/]+)/",
        crate::path_class::JVM_TEST_SOURCE_ROOT,
        r"(?:^|[/_])tests?\.(?:go|blood|goose|rs|py)$",
        r"(?:^|/)test_[^/]+\.py$",
        r"\.(?:test|spec)\.[cm]?[jt]sx?$",
    ];
    regex::Regex::new(&roots.join("|")).expect("valid test path regex")
});
