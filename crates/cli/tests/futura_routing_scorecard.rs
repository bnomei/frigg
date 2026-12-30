//! Check the Frigg-first skill's intent map and guidance against expected public MCP tools.

#![allow(clippy::panic)]

use std::collections::BTreeSet;
use std::path::PathBuf;

use frigg::mcp::types::PUBLIC_TOOL_NAMES;

fn production_skill_markdown() -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join("skills/frigg-first-code-search/SKILL.md");
    assert!(
        path.is_file(),
        "production skill must exist at {} (routing scorecard)",
        path.display()
    );
    std::fs::read_to_string(&path)
        .unwrap_or_else(|err| panic!("failed to read production skill {}: {err}", path.display()))
}

fn compact_intent_map(skill: &str) -> &str {
    const MARKER: &str = "Compact intent map (same routing, shorter):";
    let after_marker = skill
        .split_once(MARKER)
        .unwrap_or_else(|| panic!("skill must include compact intent map marker: {MARKER:?}"))
        .1;
    let after_fence = after_marker
        .split_once("```text")
        .unwrap_or_else(|| panic!("compact intent map must open a ```text fence"))
        .1;
    after_fence
        .split_once("```")
        .unwrap_or_else(|| panic!("compact intent map fence must close"))
        .0
}

fn decision_table_section(skill: &str) -> &str {
    const MARKER: &str = "## Decision table";
    let after = skill
        .split_once(MARKER)
        .unwrap_or_else(|| panic!("skill must include decision table heading"))
        .1;
    after.split("\n## ").next().unwrap_or(after)
}

fn known_public_tool_tokens() -> BTreeSet<&'static str> {
    PUBLIC_TOOL_NAMES.iter().copied().collect()
}

/// Count known names by substring; this cannot detect unknown tool names or routing order.
fn extract_public_tool_mentions(text: &str) -> BTreeSet<&'static str> {
    let public = known_public_tool_tokens();
    let mut found = BTreeSet::new();
    for tool in &public {
        if text.contains(tool) {
            found.insert(*tool);
        }
    }
    found
}

fn assert_intent_line_routes(map: &str, intent_needle: &str, expected_tool: &str) {
    let line = map
        .lines()
        .map(str::trim)
        .find(|line| line.contains(intent_needle))
        .unwrap_or_else(|| {
            panic!("compact intent map missing line containing {intent_needle:?}:\n{map}")
        });
    assert!(
        line.contains(expected_tool),
        "intent {intent_needle:?} must first-route to {expected_tool:?}, got line: {line}"
    );
}

#[test]
fn futura_routing_scorecard_skill_intent_map_and_shell_card() {
    let skill = production_skill_markdown();

    assert!(
        skill.contains("Pick your scenario"),
        "skill must keep scenario-first picker heading (Pick your scenario)"
    );
    assert!(
        skill.contains("## Full shell → Frigg card")
            || skill.contains("| Shell habit | Frigg call |"),
        "skill must keep the shell → Frigg translation card"
    );

    let map = compact_intent_map(&skill);

    assert_intent_line_routes(map, "Known string or regex", "search_text");
    assert_intent_line_routes(map, "Known function/type", "search_symbol");
    assert_intent_line_routes(map, "where is X", "search_hybrid");
    assert_intent_line_routes(map, "Several guesses", "search_batch");
    assert_intent_line_routes(map, "Need proof", "read_match");
    {
        let line = map
            .lines()
            .map(str::trim)
            .find(|line| line.contains("Need impact"))
            .expect("compact intent map must include Need impact");
        assert!(
            line.contains("impact_bundle") || line.contains("find_references"),
            "Need impact must route to impact_bundle or find_references, got: {line}"
        );
    }
    assert_intent_line_routes(map, "Wrong repo", "workspace");

    assert!(
        skill.contains("BAD: hybrid -> grep") || skill.contains("hybrid -> grep"),
        "skill BAD list must contain hybrid -> grep anti-pattern"
    );
    assert!(
        skill.contains("next_actions"),
        "skill must teach canonical next_actions"
    );
    for term in [
        "snapshot=ready",
        "wait_for_refresh",
        "mode_off",
        "no_lease",
        "run_cli_index",
        "two minor releases",
    ] {
        assert!(
            skill.contains(term),
            "skill must document freshness term `{term}`"
        );
    }
    assert!(!skill.contains("run_next_action") && !skill.contains("execute_action"));
}

#[test]
fn futura_routing_scorecard_first_route_tools_subset_of_public_names() {
    let skill = production_skill_markdown();
    let public: BTreeSet<&str> = PUBLIC_TOOL_NAMES.iter().copied().collect();

    let map = compact_intent_map(&skill);
    let decision = decision_table_section(&skill);
    let mentions = extract_public_tool_mentions(map)
        .union(&extract_public_tool_mentions(decision))
        .copied()
        .collect::<BTreeSet<_>>();

    assert!(
        !mentions.is_empty(),
        "expected to extract at least one PUBLIC_TOOL_NAMES mention from intent map/decision table"
    );

    for tool in &mentions {
        assert!(
            public.contains(tool),
            "skill first-route tool `{tool}` must be in PUBLIC_TOOL_NAMES"
        );
        // The default skill must not depend on feature-gated playbook tools.
        assert!(
            !tool.starts_with("playbook_"),
            "skill first-route must not primary-route playbook tools; found `{tool}`"
        );
    }

    for required in [
        "search_text",
        "search_symbol",
        "search_hybrid",
        "search_batch",
        "read_match",
        "workspace",
        "explore",
        "impact_bundle",
    ] {
        assert!(
            mentions.contains(required) || skill.contains(&format!("`{required}`")),
            "skill should route to or cite core product tool `{required}`"
        );
        assert!(public.contains(required), "`{required}` must remain public");
    }
}

#[test]
fn composer_guidance_rejects_phantom_and_overclaiming_workflows() {
    let skill = production_skill_markdown();
    let guidance = include_str!("../src/mcp/guidance.rs");
    let reference = include_str!("../../../docs/reference.md");
    let discovery = include_str!(
        "../../../skills/frigg-first-code-search/references/discovery-and-evidence.md"
    );
    let navigation = include_str!(
        "../../../skills/frigg-first-code-search/references/navigation-and-structure.md"
    );

    for document in [skill.as_str(), guidance, reference, discovery] {
        assert!(document.contains("reciprocal_rank_fusion"));
        assert!(document.contains("consensus"));
        assert!(document.contains("continuation"));
    }
    for document in [skill.as_str(), guidance, reference] {
        assert!(document.contains("wait_for_refresh"));
        assert!(document.contains("mode_off"));
        assert!(document.contains("no_lease"));
        assert!(document.contains("frigg index"));
    }
    for document in [skill.as_str(), guidance, reference, navigation] {
        assert!(document.contains("target_ref"));
        assert!(document.contains("include_test_mentions"));
        assert!(document.contains("next_actions"));
    }

    assert!(navigation.contains("not_run_target_unresolved"));
    assert!(navigation.contains("proof_targets"));
    assert!(!skill.contains("impact_bundle(symbol, path_class=runtime)"));
    assert!(!skill.contains("default bundle omits outgoing_calls"));
    assert!(!discovery.contains("selectable merge strategy"));
}
