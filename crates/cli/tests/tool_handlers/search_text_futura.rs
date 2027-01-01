//! Exact text counts, paging, and hybrid follow-up actions across response modes.

use super::*;
use frigg::mcp::types::{ExploreResponse, ResultUnit};

#[tokio::test]
async fn search_text_exact_pages_preserve_raw_total_and_exhaust_without_duplicates() {
    let workspace_root = fresh_fixture_root("tool-handlers-search-text-continuation");
    fs::write(workspace_root.join("src/a.rs"), "needle\nneedle\n")
        .expect("seed first exact-search page fixture");
    fs::write(workspace_root.join("src/b.rs"), "needle\n")
        .expect("seed later exact-search page fixture");
    let server = server_for_workspace_root(&workspace_root).await;
    let params = SearchTextParams {
        query: "needle".to_owned(),
        pattern_type: Some(SearchPatternType::Literal),
        limit: Some(1),
        response_mode: Some(ResponseMode::Compact),
        ..Default::default()
    };

    let first = server
        .search_text(Parameters(params.clone()))
        .await
        .expect("first exact-search page should succeed")
        .0;
    assert_eq!(first.total_matches, 3);
    assert_eq!(first.completeness.unit, ResultUnit::Occurrence);
    assert_eq!(first.completeness.total, Some(3));
    assert_eq!(first.completeness.returned, 1);
    assert!(!first.completeness.complete);
    assert!(first.completeness.truncated);
    let second_params = SearchTextParams {
        continuation: first.completeness.continuation.clone(),
        ..params.clone()
    };
    let second = server
        .search_text(Parameters(second_params))
        .await
        .expect("second exact-search page should succeed")
        .0;
    let third_params = SearchTextParams {
        continuation: second.completeness.continuation.clone(),
        ..params.clone()
    };
    let third = server
        .search_text(Parameters(third_params))
        .await
        .expect("third exact-search page should succeed")
        .0;

    assert!(third.completeness.complete);
    assert_eq!(third.completeness.returned, 1);
    assert_eq!(third.completeness.total, Some(3));
    assert_eq!(third.completeness.continuation, None);
    let rows = [first, second, third]
        .into_iter()
        .flat_map(|page| page.matches)
        .map(|matched| (matched.path, matched.line, matched.column))
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(
        rows.len(),
        3,
        "continuation must not duplicate or omit rows"
    );

    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn search_rows_show_the_part_of_a_long_line_around_the_match() {
    let workspace_root = fresh_fixture_root("tool-handlers-long-lines");
    let long = format!("{}needle_one();{}", "€".repeat(200), "x".repeat(1000));
    let full = format!("{}needle_one();", "a".repeat(487));
    let at_end = format!("{}needle_end;", "é".repeat(400));
    fs::write(
        workspace_root.join("src/app.min.js"),
        format!("{}\n{long}\n{full}\n{at_end}\n", "b".repeat(501)),
    )
    .expect("seed long lines");
    // The 100-byte lookback lands inside a euro sign, so the excerpt starts 102 bytes back.
    let shown = format!("…{}needle_one();{}…", "€".repeat(34), "x".repeat(385));
    let before = format!("{}…", "b".repeat(500));

    let server = extended_runtime_server_for_workspace_root(&workspace_root).await;
    let text = |context_lines| {
        server.search_text(Parameters(SearchTextParams {
            query: "needle_one".to_owned(),
            context_lines,
            ..Default::default()
        }))
    };
    let rows = text(None).await.expect("search_text should succeed").0;
    let excerpts: Vec<&str> = rows.matches.iter().map(|row| &*row.excerpt).collect();
    assert_eq!(excerpts, [&*shown, &*full]);
    assert_eq!(
        rows.matches[0].column, 601,
        "columns count from the start of the line"
    );

    let rows = server
        .search_text(Parameters(SearchTextParams {
            query: "needle_end;".to_owned(),
            ..Default::default()
        }))
        .await
        .expect("search_text should succeed")
        .0;
    let end = format!("…{}needle_end;", "é".repeat(244));
    assert_eq!(
        &*rows.matches[0].excerpt, end,
        "the end of a line is not cut"
    );

    let rows = text(Some(1)).await.expect("search_text should succeed").0;
    let window = format!("{before}\n{shown}\n{full}");
    assert_eq!(&*rows.matches[0].excerpt, window);

    let explore: ExploreResponse = structured_tool_result(
        server
            .explore(Parameters(ExploreParams {
                path: "src/app.min.js".to_owned(),
                repository_id: None,
                operation: ExploreOperation::Probe,
                query: Some("needle_one".to_owned()),
                pattern_type: None,
                anchor: None,
                context_lines: Some(1),
                max_matches: None,
                resume_from: None,
                continuation: None,
                presentation_mode: None,
                include_context_efficiency: Some(true),
            }))
            .await
            .expect("explore should succeed"),
    );
    assert_eq!(explore.matches[0].excerpt, shown);
    assert_eq!(explore.matches[0].window.content, window);
    assert_eq!(explore.matches[0].window.bytes, window.len());

    let hybrid = server
        .search_hybrid(Parameters(SearchHybridParams {
            query: "needle_one".to_owned(),
            ..Default::default()
        }))
        .await
        .expect("search_hybrid should succeed")
        .0;
    let row = hybrid
        .matches
        .iter()
        .find(|row| row.path == "src/app.min.js");
    let excerpt = &row.expect("the file should be found").excerpt;
    assert!([&shown, &full].contains(&excerpt), "{excerpt}");

    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn search_text_count_only_echoes_flag_and_total() {
    let workspace_root = fresh_fixture_root("tool-handlers-search-text-count-only");
    let server = server_for_workspace_root(&workspace_root).await;

    let response = server
        .search_text(Parameters(SearchTextParams {
            query: "greeting".to_owned(),
            pattern_type: Some(SearchPatternType::Literal),
            repository_id: None,
            path_regex: Some("^src/".to_owned()),
            limit: None,
            context_lines: None,
            case_sensitive: None,
            ignore_case: None,
            word: None,
            files_with_matches: None,
            count_only: Some(true),
            glob: None,
            exclude_glob: None,
            include_hidden: None,
            max_count_per_file: None,
            collapse_by_file: None,
            continuation: None,
            response_mode: Some(ResponseMode::Compact),
            include_context_efficiency: None,
        }))
        .await
        .expect("count_only search_text should succeed")
        .0;

    assert_eq!(response.count_only, Some(true));
    assert!(
        response.total_matches > 0,
        "count_only should report total_matches: {response:?}"
    );
    assert!(
        response.matches.is_empty(),
        "count_only intentionally returns empty matches[]"
    );
    assert!(response.result_handle.is_none());
    assert!(response.latency_class.is_some());

    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn search_text_scope_echo_and_regex_trap() {
    let workspace_root = fresh_fixture_root("tool-handlers-search-text-scope-regex");
    let server = server_for_workspace_root(&workspace_root).await;

    let scoped = server
        .search_text(Parameters(SearchTextParams {
            query: "greeting".to_owned(),
            pattern_type: Some(SearchPatternType::Literal),
            repository_id: None,
            path_regex: Some("^src/".to_owned()),
            limit: Some(5),
            context_lines: None,
            case_sensitive: None,
            ignore_case: None,
            word: None,
            files_with_matches: None,
            count_only: None,
            glob: None,
            exclude_glob: None,
            include_hidden: None,
            max_count_per_file: None,
            collapse_by_file: None,
            continuation: None,
            response_mode: Some(ResponseMode::Compact),
            include_context_efficiency: None,
        }))
        .await
        .expect("scoped search_text should succeed")
        .0;
    assert!(
        scoped
            .recovery
            .scope
            .as_ref()
            .and_then(|scope| scope.path_regex.as_deref())
            == Some("^src/"),
        "applied scope should echo path_regex: {:?}",
        scoped.recovery.scope
    );

    let regex_trap = server
        .search_text(Parameters(SearchTextParams {
            query: "foo|bar_nomatch_unique".to_owned(),
            pattern_type: Some(SearchPatternType::Literal),
            repository_id: None,
            path_regex: Some("^src/".to_owned()),
            limit: Some(5),
            context_lines: None,
            case_sensitive: None,
            ignore_case: None,
            word: None,
            files_with_matches: None,
            count_only: None,
            glob: None,
            exclude_glob: None,
            include_hidden: None,
            max_count_per_file: None,
            collapse_by_file: None,
            continuation: None,
            response_mode: Some(ResponseMode::Compact),
            include_context_efficiency: None,
        }))
        .await
        .expect("regex-trap search_text should succeed")
        .0;
    assert_eq!(regex_trap.total_matches, 0);
    assert_eq!(
        regex_trap.recovery.error_code.as_deref(),
        Some("QUERY_LOOKS_LIKE_REGEX")
    );
    assert!(
        regex_trap
            .recovery
            .suggested_next
            .iter()
            .any(|next| next.pattern_type.as_deref() == Some("regex")),
        "regex trap should suggest pattern_type=regex: {:?}",
        regex_trap.recovery.suggested_next
    );

    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn search_hybrid_compact_includes_discovery_pivots() {
    let workspace_root = fresh_fixture_root("tool-handlers-search-hybrid-pivots");
    let server = server_for_workspace_root(&workspace_root).await;

    let response = server
        .search_hybrid(Parameters(SearchHybridParams {
            query: "where is greeting defined".to_owned(),
            repository_id: None,
            language: None,
            limit: Some(10),
            weights: None,
            semantic: Some(false),
            response_mode: Some(ResponseMode::Compact),
            include_context_efficiency: None,
        }))
        .await
        .expect("search_hybrid should succeed")
        .0;

    assert_eq!(
        response.ranking_note.as_deref(),
        Some("discovery_only; lexical_only (semantic not contributing); confirm with exact search"),
        "semantic:false → lexical_only ranking_note (mode cliff, not readiness dump)"
    );
    assert!(
        !response.recovery.suggested_next.is_empty() || response.ranking_note.is_some(),
        "hybrid compact must surface pivots on empty or non-empty: {:?}",
        response.recovery
    );
    if !response.matches.is_empty() {
        assert!(
            response.best_pivot_path.is_some() || !response.recovery.suggested_next.is_empty(),
            "non-empty hybrid should expose best_pivot_path or suggested_next"
        );
    }

    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn search_hybrid_compact_and_full_keep_canonical_actions_identical() {
    fn normalize_issued_result_handles(value: &mut serde_json::Value) {
        match value {
            serde_json::Value::Object(object) => {
                if object.get("kind").and_then(serde_json::Value::as_str) == Some("result_match") {
                    object.insert(
                        "result_handle".to_owned(),
                        serde_json::Value::String("<issued-result-handle>".to_owned()),
                    );
                }
                for child in object.values_mut() {
                    normalize_issued_result_handles(child);
                }
            }
            serde_json::Value::Array(values) => {
                for child in values {
                    normalize_issued_result_handles(child);
                }
            }
            _ => {}
        }
    }

    let workspace_root = fresh_fixture_root("tool-handlers-search-hybrid-action-parity");
    let server = server_for_workspace_root(&workspace_root).await;
    let params = SearchHybridParams {
        query: "where is greeting defined".to_owned(),
        repository_id: None,
        language: None,
        limit: Some(10),
        weights: None,
        semantic: Some(false),
        response_mode: Some(ResponseMode::Compact),
        include_context_efficiency: None,
    };
    let compact = server
        .search_hybrid(Parameters(params.clone()))
        .await
        .expect("compact search_hybrid should succeed")
        .0;
    let full = server
        .search_hybrid(Parameters(SearchHybridParams {
            response_mode: Some(ResponseMode::Full),
            ..params
        }))
        .await
        .expect("full search_hybrid should succeed")
        .0;

    let mut compact_actions = serde_json::to_value(&compact.recovery.next_actions)
        .expect("compact canonical actions serialize");
    let mut full_actions = serde_json::to_value(&full.recovery.next_actions)
        .expect("full canonical actions serialize");
    normalize_issued_result_handles(&mut compact_actions);
    normalize_issued_result_handles(&mut full_actions);
    assert_eq!(
        compact_actions, full_actions,
        "response detail must not change executable action ids, roles, target kind, or dependencies"
    );
    assert_eq!(
        compact.recovery.suggested_next,
        compact
            .recovery
            .next_actions
            .iter()
            .map(|action| action.to_legacy_suggestion())
            .collect::<Vec<_>>(),
        "compact legacy suggestions are generated from canonical actions"
    );
    assert_eq!(
        full.recovery.suggested_next,
        full.recovery
            .next_actions
            .iter()
            .map(|action| action.to_legacy_suggestion())
            .collect::<Vec<_>>(),
        "full legacy suggestions are generated from canonical actions"
    );

    cleanup_workspace_root(&workspace_root);
}
