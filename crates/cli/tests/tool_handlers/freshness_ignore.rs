//! Freshness and ignore-truth integration tests.

use super::*;
use frigg::mcp::types::{
    ReadFileResponse, WorkspaceDirtyScope, WorkspaceGateAction, WorkspacePostEditStrategy,
    WorkspaceSnapshotFreshnessState, WorkspaceToolFreshnessAvailability,
};

#[tokio::test]
async fn gitignored_tmp_content_absent_from_search_text_but_on_disk() {
    let workspace_root = fresh_fixture_root("tool-handlers-gitignore-search");
    // Fixture seeds src/ignored.tmp with "temporary artifact" and .gitignore "*.tmp".
    assert!(
        workspace_root.join("src/ignored.tmp").is_file(),
        "fixture must keep ignored.tmp on disk"
    );
    let on_disk = fs::read_to_string(workspace_root.join("src/ignored.tmp"))
        .expect("ignored.tmp should be readable from disk");
    assert!(
        on_disk.contains("temporary artifact"),
        "disk content should be present even when ignored"
    );

    let server = server_for_workspace_root(&workspace_root).await;

    let response = server
        .search_text(Parameters(SearchTextParams {
            query: "temporary artifact".to_owned(),
            pattern_type: Some(SearchPatternType::Literal),
            repository_id: None,
            path_regex: None,
            limit: Some(20),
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
        .expect("search_text should succeed")
        .0;

    assert_eq!(
        response.total_matches, 0,
        "gitignored *.tmp content must not appear in indexed search_text: {response:?}"
    );
    assert!(
        response
            .matches
            .iter()
            .all(|m| !m.path.ends_with("ignored.tmp")),
        "ignored.tmp must not appear in matches: {:?}",
        response.matches
    );

    // Direct read of an indexed path still works (live disk path for known files).
    let read = server
        .read_file(Parameters(ReadFileParams {
            path: "src/lib.rs".to_owned(),
            repository_id: None,
            max_bytes: None,
            start_line: None,
            end_line: None,
            line_count: None,
            presentation_mode: Some(ReadPresentationMode::Json),
            include_context_efficiency: None,
        }))
        .await
        .map(structured_tool_result::<ReadFileResponse>)
        .expect("read_file of indexed source should succeed");
    assert_eq!(read.path, "src/lib.rs");

    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn workspace_gate_live_disk_for_touched_dirty_paths() {
    let workspace_root = fresh_fixture_root("tool-handlers-workspace-live-disk");
    let repository_id = stable_public_repository_id_for_root(&workspace_root);
    // Seed a ready index so the gate prefers path-scoped live-disk over reindex.
    seed_manifest_snapshot(
        &workspace_root,
        &repository_id,
        "snapshot-gate-001",
        &["src/lib.rs", "src/nested/data.txt", "README.md"],
    );
    let server = server_for_workspace_root(&workspace_root).await;

    server.test_mark_workspace_dirty_root(&workspace_root);
    server.test_record_gate_dirty_paths(&repository_id, &[String::from("src/lib.rs")], &[]);

    let response = server
        .workspace(Parameters(WorkspaceParams::default()))
        .await
        .expect("workspace should return gate status")
        .0;

    assert_eq!(
        response.working_tree_dirty,
        Some(true),
        "dirty root / changed paths must set working_tree_dirty"
    );
    assert!(
        response
            .changed_paths_since_snapshot
            .iter()
            .any(|path| path == "src/lib.rs"),
        "changed_paths_since_snapshot should include path-scoped dirty path: {:?}",
        response.changed_paths_since_snapshot
    );
    assert_eq!(
        response.recommended_action,
        Some(WorkspaceGateAction::UseLiveDiskForTouchedFiles),
        "dirty touched paths with ready index should advise path-scoped live-disk, not repo-wide grep: {:?}",
        response.recommended_action
    );
    assert_eq!(
        response.freshness.snapshot.state,
        WorkspaceSnapshotFreshnessState::Ready,
        "the authoritative snapshot state must agree with the legacy live-disk projection"
    );
    assert_eq!(
        response.freshness.dirty_scope,
        WorkspaceDirtyScope::KnownChangedPaths,
        "known pending paths must not be collapsed into repository-wide unknown dirtiness"
    );
    assert_eq!(
        response.freshness.post_edit.strategy,
        WorkspacePostEditStrategy::UseLiveDiskForTouchedFiles,
        "legacy use_live_disk_for_touched_files must be projected from authoritative post_edit"
    );
    assert!(
        response
            .freshness
            .tool_capabilities
            .iter()
            .any(|capability| {
                capability.tool_name == "search_text"
                    && capability.availability == WorkspaceToolFreshnessAvailability::StalePossible
            }),
        "index-backed tools must fail closed for changed paths: {:?}",
        response.freshness.tool_capabilities
    );
    assert!(
        response
            .fresh_enough_for
            .as_ref()
            .is_some_and(|tools| tools.iter().any(|tool| tool == "read_file")),
        "live-disk advice should still allow read_file for touched paths: {:?}",
        response.fresh_enough_for
    );

    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn search_symbol_and_hybrid_emit_latency_class() {
    let workspace_root = fresh_fixture_root("tool-handlers-latency-class");
    let server = server_for_workspace_root(&workspace_root).await;

    let symbol = server
        .search_symbol(Parameters(SearchSymbolParams {
            query: "greeting".to_owned(),
            repository_id: None,
            path_class: Some(SearchSymbolPathClass::Runtime),
            path_regex: Some("^src/".to_owned()),
            limit: Some(5),
            continuation: None,
            response_mode: Some(ResponseMode::Compact),
        }))
        .await
        .expect("search_symbol should succeed")
        .0;
    assert!(
        symbol.latency_class.is_some(),
        "search_symbol must emit latency_class: {symbol:?}"
    );

    let hybrid = server
        .search_hybrid(Parameters(SearchHybridParams {
            query: "greeting helper".to_owned(),
            repository_id: None,
            language: None,
            limit: Some(5),
            weights: None,
            semantic: Some(false),
            response_mode: Some(ResponseMode::Compact),
            include_context_efficiency: None,
        }))
        .await
        .expect("search_hybrid should succeed")
        .0;
    assert!(
        hybrid.latency_class.is_some(),
        "search_hybrid must emit latency_class: {hybrid:?}"
    );

    cleanup_workspace_root(&workspace_root);
}

/// Whether each tool that looks at all files calls its answer complete.
#[cfg(unix)]
async fn tools_with_complete_answers(server: &FriggMcpServer) -> Vec<&'static str> {
    fn parameters<T: DeserializeOwned>(json: serde_json::Value) -> Parameters<T> {
        Parameters(serde_json::from_value(json).expect("the parameters are valid"))
    }
    let query = "(function_item) @function";
    let probes = serde_json::json!([
        {"id": "text", "kind": "text", "query": "greeting"},
        {"id": "other", "kind": "text", "query": "hello"},
    ]);
    let text = server.search_text(parameters(serde_json::json!({"query": "greeting"})));
    let text = text.await.expect("search_text").0;
    let count = serde_json::json!({"query": "greeting", "count_only": true});
    let count = server.search_text(parameters(count)).await;
    let count = count.expect("search_text with count_only").0;
    let batch = server.search_batch(parameters(serde_json::json!({"probes": probes})));
    let batch = batch.await.expect("search_batch").0;
    let symbols = server.search_symbol(parameters(serde_json::json!({"query": "greeting"})));
    let symbols = symbols.await.expect("search_symbol").0;
    let structure = serde_json::json!({"query": query, "language": "rust"});
    let structure = server.search_structural(parameters(structure)).await;
    let structure = structure.expect("search_structural").0;
    let files = server.list_files(parameters(serde_json::json!({}))).await;
    let files = files.expect("list_files").0;
    let answers = [
        ("search_text", text.completeness),
        ("count_only", count.completeness),
        ("search_batch", batch.completeness),
        ("search_symbol", symbols.completeness),
        ("search_structural", structure.completeness),
        ("list_files", files.completeness),
    ];
    let complete = answers.iter().filter(|(_, found)| found.complete);
    complete.map(|(tool, _)| *tool).collect()
}

#[cfg(unix)]
#[tokio::test]
async fn answers_are_not_complete_while_something_cannot_be_read() {
    use std::os::unix::fs::PermissionsExt;
    let root = fresh_fixture_root("tool-handlers-unreadable");
    let (file, folder) = (root.join("src/new.rs"), root.join("src/closed"));
    let index = || {
        let db_path = ensure_provenance_db_parent_dir(&root).expect("storage path");
        let mode = frigg::indexer::IndexMode::Full;
        frigg::indexer::index_repository("repo-001", &root, &db_path, mode).expect("index run");
    };
    let close = |path: &Path, mode| {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("rights");
    };
    // The names in an unreadable folder are not known, but the one of an unreadable file is.
    for (closed, mode, complete) in [(&file, 0o644, &["list_files"][..]), (&folder, 0o755, &[])] {
        index();
        let server = server_for_workspace_root(&root).await;
        let all = tools_with_complete_answers(&server).await;
        assert_eq!(all.len(), 6, "{all:?}");
        if closed == &folder {
            fs::create_dir(&folder).expect("new folder");
            fs::write(folder.join("inner.rs"), "pub fn greeting() {}\n").expect("new file");
        } else {
            fs::write(&file, "pub fn greeting() {}\n").expect("new file");
        }
        close(closed, 0);
        // Root can read everything.
        let is_closed = fs::read_dir(closed).is_err() && fs::read(closed).is_err();
        for state in [
            "not indexed",
            "left out by an index run",
            "asked again",
            "next to an edited file",
        ] {
            if state == "next to an edited file" {
                fs::write(
                    root.join("README.md"),
                    format!("# Edited\n{}\n", closed.display()),
                )
                .expect("edit");
            }
            if is_closed {
                let found = tools_with_complete_answers(&server).await;
                assert_eq!(found, complete, "{} {state}", closed.display());
                let ranked = serde_json::json!({"query": "greeting", "response_mode": "full"});
                let ranked = serde_json::from_value(ranked).expect("valid parameters");
                let ranked = server.search_hybrid(Parameters(ranked)).await;
                let ranked = ranked.expect("search_hybrid").0.metadata.expect("metadata");
                assert!(ranked.diagnostics.total > 0, "{} {state}", closed.display());
                let elsewhere = serde_json::json!({"query": "Fixture", "path_regex": "^README"});
                let elsewhere = serde_json::from_value(elsewhere).expect("valid parameters");
                let elsewhere = server.search_text(Parameters(elsewhere)).await;
                let elsewhere = elsewhere.expect("search_text in another file").0;
                assert_eq!(elsewhere.completeness.complete, closed == &file, "{state}");
            }
            if state == "not indexed" {
                index();
            }
        }
        close(closed, mode);
        let all = tools_with_complete_answers(&server).await;
        assert_eq!(all.len(), 6, "{} {all:?}", closed.display());
    }
    cleanup_workspace_root(&root);
}
