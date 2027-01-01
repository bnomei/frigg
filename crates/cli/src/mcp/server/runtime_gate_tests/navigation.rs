#![allow(clippy::panic)]

//! MCP navigation from cached symbol corpora and SCIP graphs through cursor selection
//! to the result handles retained in compact responses.

use super::*;
use crate::domain::model::{ReferenceMatch, ReferenceMatchKind};
use crate::mcp::server_state::NavigationTargetSelection;
use crate::mcp::types::{
    CallHierarchyMatch, FindDeclarationsResponse, FindImplementationsResponse,
    FindReferencesResponse, ImplementationMatch, IncomingCallsResponse, NavigationAvailability,
    NavigationLocation, NavigationMode, OutgoingCallsResponse, RecoveryFields, ResultUnit,
};
use rmcp::model::ErrorCode;
use serde::Serialize;

#[test]
fn precise_graph_prewarm_populates_latest_precise_cache() {
    let workspace_root = temp_workspace_root("precise-prewarm");
    fs::create_dir_all(workspace_root.join("src"))
        .expect("failed to create workspace src directory");
    fs::write(
        workspace_root.join("src/lib.rs"),
        "pub struct User;\n\npub fn current_user() -> User { User }\n",
    )
    .expect("failed to write source fixture");
    write_scip_protobuf_fixture(&workspace_root, "fixture.scip");

    let config = FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
        .expect("workspace root must produce valid config");
    let server = FriggMcpServer::new_with_runtime_options(config, false);
    let workspace = server
        .runtime_state
        .workspace_registry
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .known_workspaces()
        .into_iter()
        .next()
        .expect("server should register workspace");
    server
        .adopt_workspace(&workspace, true)
        .expect("server should adopt known workspace");

    let _ = server.prewarm_precise_graph_for_workspace(&workspace);

    let cached = server
        .cached_precise_graph(&workspace.repository_id, &workspace.root)
        .expect("precise prewarm should populate the precise graph cache");
    assert_eq!(cached.ingest_stats.artifacts_ingested, 1);
    assert_eq!(cached.ingest_stats.artifacts_failed, 0);
    assert_eq!(
        cached.coverage_mode,
        crate::mcp::server_state::PreciseCoverageMode::Full
    );
    assert!(
        server
            .cache_state
            .symbol_corpus_cache
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .keys()
            .any(|repository_id| *repository_id == workspace.repository_id),
        "precise prewarm should also warm the symbol corpus cache used by navigation"
    );

    let _ = fs::remove_dir_all(workspace_root);
}

#[tokio::test]
async fn hybrid_search_finds_symbols_of_its_results_without_a_corpus() {
    let workspace_root = temp_workspace_root("hybrid-without-corpus");
    let write = |path: &str, source: &str| {
        let path = workspace_root.join(path);
        fs::create_dir_all(path.parent().expect("fixture parent"))
            .expect("failed to create fixture directory");
        fs::write(path, source).expect("failed to write source fixture");
    };
    write("src/lib.rs", "// Totals\npub fn parse_invoice() {}\n");
    write(
        "src/Invoice.php",
        "<?php\nnamespace App\\Billing;\n\nclass Invoice {}\n",
    );
    // Text search includes this Git-ignored file, but the index omits it.
    write(".gitignore", "/setup.py\n");
    write("setup.py", "def parse_invoice(): pass\n");
    let config = FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
        .expect("workspace root must produce valid config");
    let server = FriggMcpServer::new_with_runtime_options(config, false);
    let workspace = server.known_workspaces().remove(0);
    server
        .adopt_workspace(&workspace, true)
        .expect("server should adopt known workspace");

    for (query, found) in [
        ("Parse_Invoice", ["setup.py", "src/lib.rs"].as_slice()),
        ("App\\Billing\\Invoice", ["src/Invoice.php"].as_slice()),
    ] {
        let params = serde_json::json!({ "query": query, "response_mode": "full" });
        let response = server
            .search_hybrid_impl(serde_json::from_value(params).expect("valid parameters"))
            .await
            .expect("search_hybrid should succeed")
            .0;
        for path in found {
            assert!(
                response.matches.iter().any(|row| row.path == *path),
                "{query} should find {path}"
            );
        }
        let symbol_hits = response
            .metadata
            .and_then(|metadata| metadata.exact_pivot_assistance)
            .expect("a name should be looked up as a symbol")
            .exact_symbol_hit_count;
        assert_eq!(symbol_hits, 1, "{query}");
    }
    assert!(
        server
            .take_cached_symbol_corpus(&workspace.repository_id)
            .is_none(),
        "a search must not wait for the symbols of the whole repository"
    );

    let _ = fs::remove_dir_all(workspace_root);
}

#[test]
fn scip_data_is_loaded_once_and_kept_until_the_set_of_scip_files_changes() {
    let workspace_root = temp_workspace_root("scip-data-kept");
    let source = workspace_root.join("src/lib.rs");
    fs::create_dir_all(workspace_root.join("src")).expect("failed to create source directory");
    fs::write(
        &source,
        "pub struct User;\n\npub fn current_user() -> User { User }\n",
    )
    .expect("failed to write source fixture");
    write_scip_protobuf_fixture(&workspace_root, "one.scip");

    let config = FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
        .expect("workspace root must produce valid config");
    let server = FriggMcpServer::new_with_runtime_options(config, false);
    let workspace = server
        .known_workspaces()
        .into_iter()
        .next()
        .expect("server should register workspace");
    server
        .adopt_workspace(&workspace, true)
        .expect("server should adopt known workspace");
    let load = || {
        let corpus = server
            .collect_repository_symbol_corpora(Some(&workspace.repository_id))
            .expect("symbol corpus should build")
            .remove(0);
        server
            .precise_graph_for_corpus(&corpus, server.find_references_resource_budgets())
            .expect("SCIP data should load")
    };

    let first = load();
    assert_eq!(first.graph.precise_counts().occurrences, 2);
    let corpus = server
        .collect_repository_symbol_corpora(Some(&workspace.repository_id))
        .expect("symbol corpus should build")
        .remove(0);
    for _ in 0..20 {
        drop(server.take_cached_precise_graph(&workspace.repository_id));
        let start = std::sync::Barrier::new(8);
        let graphs = std::thread::scope(|scope| {
            let requests = std::array::from_fn::<_, 8, _>(|_| {
                scope.spawn(|| {
                    start.wait();
                    server
                        .precise_graph_for_corpus(
                            &corpus,
                            server.find_references_resource_budgets(),
                        )
                        .expect("SCIP data should load")
                        .graph
                })
            });
            requests.map(|request| request.join().expect("request should not panic"))
        });
        assert!(
            graphs.iter().all(|graph| Arc::ptr_eq(graph, &graphs[0])),
            "concurrent requests must share one load"
        );
    }
    let first = load();

    let edit_source = |content: &str| {
        fs::write(&source, content).expect("failed to edit source fixture");
        let report = server.repository_cache_invalidation_callback();
        let paths = ["src/lib.rs".to_owned()];
        for change in [
            RepositoryCacheInvalidation::FilesChanged,
            RepositoryCacheInvalidation::IndexChanged,
        ] {
            report(&workspace.repository_id, change(&paths));
        }
    };
    edit_source("pub struct User;\n");
    assert!(
        Arc::ptr_eq(&load().graph, &first.graph),
        "a source edit must not cost a load"
    );
    server.invalidate_workspace_index_runtime_caches(&workspace, true);
    assert!(
        Arc::ptr_eq(&load().graph, &first.graph),
        "an attach must not cost a load"
    );

    write_scip_protobuf_fixture(&workspace_root, "two.scip");
    assert_eq!(load().ingest_stats.artifacts_ingested, 2, "file added");
    let exclude = |patterns: &str| {
        fs::write(
            workspace_root.join(".frigg/precise.json"),
            format!(r#"{{"precise": {{"ingest_excludes": [{patterns}]}}}}"#),
        )
        .expect("failed to write precise config");
    };
    exclude(r#"".frigg/scip/two.scip""#);
    assert_eq!(load().ingest_stats.artifacts_ingested, 1, "file excluded");
    exclude("");
    assert_eq!(load().ingest_stats.artifacts_ingested, 2, "file back");
    fs::remove_file(workspace_root.join(".frigg/scip/one.scip")).expect("failed to remove SCIP");
    assert_eq!(load().ingest_stats.artifacts_ingested, 1, "file removed");

    fs::write(workspace_root.join(".frigg/scip/two.scip"), [0xff; 64])
        .expect("failed to break SCIP fixture");
    let broken = load();
    assert_eq!(broken.ingest_stats.artifacts_failed, 1, "file replaced");
    assert!(Arc::ptr_eq(&load().graph, &broken.graph));
    edit_source("pub struct User;\npub struct Group;\n");
    assert!(
        !Arc::ptr_eq(&load().graph, &broken.graph),
        "a failed file gets another try after an edit"
    );

    let _ = fs::remove_dir_all(workspace_root);
}

#[test]
fn precise_definition_fast_path_resolves_location_without_symbol_corpus_rebuild() {
    let workspace_root = temp_workspace_root("precise-fast-path");
    fs::create_dir_all(workspace_root.join("src"))
        .expect("failed to create workspace src directory");
    fs::write(
        workspace_root.join("src/lib.rs"),
        "pub struct User;\n\npub fn current_user() -> User { User }\n",
    )
    .expect("failed to write source fixture");
    write_scip_protobuf_fixture(&workspace_root, "fixture.scip");

    let config = FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
        .expect("workspace root must produce valid config");
    let server = FriggMcpServer::new_with_runtime_options(config, false);
    let workspace = server
        .runtime_state
        .workspace_registry
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .known_workspaces()
        .into_iter()
        .next()
        .expect("server should register workspace");
    server
        .adopt_workspace(&workspace, true)
        .expect("server should adopt known workspace");
    let corpora = server
        .collect_repository_symbol_corpora(Some(&workspace.repository_id))
        .expect("symbol corpus should build before precise fast path");

    let precise_graph = server
        .precise_graph_for_corpus(&corpora[0], server.find_references_resource_budgets())
        .expect("SCIP fixture should load");
    let targets = FriggMcpServer::precise_symbols_at(
        &precise_graph.graph,
        &corpora[0],
        "src/lib.rs",
        1,
        Some(13),
    );
    let response = FriggMcpServer::try_precise_definition_fast_path(
        &corpora[0],
        precise_graph,
        targets,
        false,
        ("src/lib.rs", 1, Some(13)),
        &serde_json::json!({
            "mode": "manifest_only",
            "cacheable": true,
            "repositories": []
        }),
    )
    .expect("cached precise fast path should resolve a definition");
    assert_eq!(response.1, workspace.repository_id);
    assert_eq!(response.2, "scip-rust pkg repo#User");
    assert_eq!(response.3, "precise");
    assert_eq!(response.0.0.matches.len(), 1);
    assert_eq!(response.0.0.matches[0].path, "src/lib.rs");
    assert_eq!(response.0.0.matches[0].line, 1);
    let metadata = response.0.0.metadata.expect("metadata should be present");
    assert_eq!(
        metadata["freshness_basis"]["mode"],
        serde_json::json!("manifest_only")
    );

    let _ = fs::remove_dir_all(workspace_root);
}

#[test]
fn symbol_corpus_uses_runtime_repository_id_for_validated_live_storage() {
    let workspace_root = temp_workspace_root("symbol-corpus-runtime-repository-id");
    fs::create_dir_all(workspace_root.join("src"))
        .expect("failed to create workspace src directory");
    fs::write(
        workspace_root.join("src/manifest.rs"),
        "pub struct StoredOnly;\n",
    )
    .expect("failed to write manifest-backed source fixture");
    fs::write(workspace_root.join("src/live.rs"), "pub struct LiveOnly;\n")
        .expect("failed to write live-only source fixture");

    let config = FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
        .expect("workspace root must produce valid config");
    let server = FriggMcpServer::new_with_runtime_options(config, false);
    let workspace = server
        .runtime_state
        .workspace_registry
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .known_workspaces()
        .into_iter()
        .next()
        .expect("server should register workspace");
    server
        .adopt_workspace(&workspace, true)
        .expect("server should adopt known workspace");
    assert_ne!(workspace.repository_id, workspace.runtime_repository_id);
    seed_manifest_snapshot(
        &workspace_root,
        &workspace.runtime_repository_id,
        "snapshot-runtime",
        &["src/manifest.rs"],
    );

    let corpora = server
        .collect_repository_symbol_corpora(Some(&workspace.repository_id))
        .expect("symbol corpus should build from runtime manifest storage");
    assert_eq!(corpora.len(), 1);
    let corpus = &corpora[0];
    assert_eq!(corpus.repository_id, workspace.repository_id);
    assert_eq!(
        corpus.runtime_repository_id,
        workspace.runtime_repository_id
    );
    let canonical_workspace_root = workspace_root
        .canonicalize()
        .expect("workspace root should canonicalize");
    let source_paths = corpus
        .source_paths
        .iter()
        .map(|path| {
            path.strip_prefix(&canonical_workspace_root)
                .unwrap_or(path)
                .to_path_buf()
        })
        .collect::<Vec<_>>();
    assert_eq!(
        source_paths,
        vec![
            PathBuf::from("src/live.rs"),
            PathBuf::from("src/manifest.rs")
        ]
    );
    assert!(
        corpus
            .symbols
            .iter()
            .any(|symbol| symbol.name == "StoredOnly")
    );
    assert!(
        corpus
            .symbols
            .iter()
            .any(|symbol| symbol.name == "LiveOnly")
    );

    let _ = fs::remove_dir_all(workspace_root);
}

#[tokio::test]
async fn inspect_syntax_tree_returns_focus_and_ancestor_stack() {
    let workspace_root = temp_workspace_root("inspect-syntax-tree");
    fs::create_dir_all(workspace_root.join("src"))
        .expect("failed to create workspace src directory");
    fs::write(
        workspace_root.join("src/lib.rs"),
        "pub fn greet() {\n    helper();\n}\n\nfn helper() {}\n",
    )
    .expect("failed to write source fixture");

    let server = FriggMcpServer::new(
        FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
            .expect("workspace root must produce valid config"),
    );
    let workspace = server
        .runtime_state
        .workspace_registry
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .known_workspaces()
        .into_iter()
        .next()
        .expect("server should register workspace");
    server
        .adopt_workspace(&workspace, true)
        .expect("server should adopt known workspace");
    let repository_id = workspace.repository_id.clone();
    let response = server
        .inspect_syntax_tree(rmcp::handler::server::wrapper::Parameters(
            InspectSyntaxTreeParams {
                path: "src/lib.rs".to_owned(),
                repository_id: Some(repository_id),
                line: Some(2),
                column: Some(6),
                max_ancestors: Some(4),
                max_children: Some(6),
                include_follow_up_structural: None,
            },
        ))
        .await
        .expect("inspect_syntax_tree should succeed")
        .0;

    assert_eq!(response.language, "rust");
    assert_eq!(response.path, "src/lib.rs");
    assert_eq!(response.focus.line, 2);
    assert!(
        response.focus.kind == "call_expression"
            || response
                .ancestors
                .iter()
                .any(|node| node.kind == "call_expression"),
        "expected call_expression in focus or ancestor stack, got focus={:?}, ancestors={:?}",
        response.focus.kind,
        response
            .ancestors
            .iter()
            .map(|node| node.kind.clone())
            .collect::<Vec<_>>()
    );

    let _ = fs::remove_dir_all(workspace_root);
}

#[tokio::test]
async fn inspect_syntax_tree_normalizes_punctuation_focus_to_useful_named_node() {
    let workspace_root = temp_workspace_root("inspect-syntax-tree-punctuation");
    fs::create_dir_all(workspace_root.join("src"))
        .expect("failed to create workspace src directory");
    fs::write(
        workspace_root.join("src/lib.rs"),
        "pub fn greet() {\n    helper();\n}\n\nfn helper() {}\n",
    )
    .expect("failed to write source fixture");

    let server = FriggMcpServer::new(
        FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
            .expect("workspace root must produce valid config"),
    );
    let workspace = server
        .runtime_state
        .workspace_registry
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .known_workspaces()
        .into_iter()
        .next()
        .expect("server should register workspace");
    server
        .adopt_workspace(&workspace, true)
        .expect("server should adopt known workspace");
    let repository_id = workspace.repository_id.clone();
    let response = server
        .inspect_syntax_tree(rmcp::handler::server::wrapper::Parameters(
            InspectSyntaxTreeParams {
                path: "src/lib.rs".to_owned(),
                repository_id: Some(repository_id),
                line: Some(2),
                column: Some(12),
                max_ancestors: Some(4),
                max_children: Some(6),
                include_follow_up_structural: None,
            },
        ))
        .await
        .expect("inspect_syntax_tree should normalize punctuation focus")
        .0;

    assert_eq!(response.focus.kind, "call_expression");
    let note_json: serde_json::Value = serde_json::from_str(
        response
            .note
            .as_ref()
            .expect("inspect_syntax_tree should emit metadata note"),
    )
    .expect("inspect note should be valid JSON");
    assert_eq!(note_json["focus_normalized"], true);
    assert_eq!(note_json["raw_focus_kind"], ")");

    let _ = fs::remove_dir_all(workspace_root);
}

#[tokio::test]
async fn inspect_syntax_tree_opt_in_returns_follow_up_structural() {
    let workspace_root = temp_workspace_root("inspect-syntax-tree-follow-up");
    fs::create_dir_all(workspace_root.join("src"))
        .expect("failed to create workspace src directory");
    fs::write(
        workspace_root.join("src/lib.rs"),
        "pub fn greet() {\n    helper();\n}\n\nfn helper() {}\n",
    )
    .expect("failed to write source fixture");

    let server = FriggMcpServer::new(
        FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
            .expect("workspace root must produce valid config"),
    );
    let workspace = server
        .runtime_state
        .workspace_registry
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .known_workspaces()
        .into_iter()
        .next()
        .expect("server should register workspace");
    server
        .adopt_workspace(&workspace, true)
        .expect("server should adopt known workspace");
    let repository_id = workspace.repository_id.clone();
    let response = server
        .inspect_syntax_tree(rmcp::handler::server::wrapper::Parameters(
            InspectSyntaxTreeParams {
                path: "src/lib.rs".to_owned(),
                repository_id: Some(repository_id),
                line: Some(2),
                column: Some(6),
                max_ancestors: Some(4),
                max_children: Some(6),
                include_follow_up_structural: Some(true),
            },
        ))
        .await
        .expect("inspect_syntax_tree should return follow-up suggestions")
        .0;

    assert_eq!(response.follow_up_structural.len(), 3);
    assert_eq!(
        response.follow_up_structural[0].params.query,
        "(call_expression) @match"
    );
    assert_eq!(
        response.follow_up_structural[0]
            .params
            .path_regex
            .as_deref(),
        Some("^src/lib\\.rs$")
    );
    assert_eq!(
        response.follow_up_structural[2].params.query,
        "(function_item) @match"
    );

    let _ = fs::remove_dir_all(workspace_root);
}

#[tokio::test]
async fn search_structural_invalid_query_returns_recovery_guidance() {
    let workspace_root = temp_workspace_root("search-structural-guidance");
    fs::create_dir_all(workspace_root.join("src"))
        .expect("failed to create workspace src directory");
    fs::write(workspace_root.join("src/lib.rs"), "pub fn greet() {}\n")
        .expect("failed to write source fixture");

    let server = FriggMcpServer::new(
        FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
            .expect("workspace root must produce valid config"),
    );
    let workspace = server
        .runtime_state
        .workspace_registry
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .known_workspaces()
        .into_iter()
        .next()
        .expect("server should register workspace");
    server
        .adopt_workspace(&workspace, true)
        .expect("server should adopt known workspace");
    let repository_id = workspace.repository_id.clone();
    let error = match server
        .search_structural(rmcp::handler::server::wrapper::Parameters(
            SearchStructuralParams {
                query: "(function_item @broken".to_owned(),
                language: Some("rust".to_owned()),
                repository_id: Some(repository_id),
                path_regex: None,
                limit: Some(10),
                result_mode: None,
                primary_capture: None,
                include_follow_up_structural: None,
                continuation: None,
            },
        ))
        .await
    {
        Ok(_) => panic!("invalid structural query must error"),
        Err(error) => error,
    };

    assert_eq!(error.code, ErrorCode::INVALID_PARAMS);
    assert_eq!(
        error
            .data
            .as_ref()
            .and_then(|value| value.get("likely_cause"))
            .and_then(|value| value.as_str()),
        Some("tree_sitter_node_shape_mismatch")
    );
    let fallback_tools = error
        .data
        .as_ref()
        .and_then(|value| value.get("fallback_tools"))
        .and_then(|value| value.as_array())
        .cloned()
        .unwrap_or_default();
    assert!(
        fallback_tools
            .iter()
            .any(|value| value.as_str() == Some("inspect_syntax_tree"))
    );

    let _ = fs::remove_dir_all(workspace_root);
}

#[test]
fn concurrent_requests_share_one_symbol_corpus_and_see_later_edits() {
    let workspace_root = temp_workspace_root("navigation-shared-corpus");
    fs::create_dir_all(workspace_root.join("src"))
        .expect("failed to create workspace src directory");
    for index in 0..64 {
        fs::write(
            workspace_root.join(format!("src/file_{index}.rs")),
            format!("fn before_{index}() {{}}\n").repeat(1 + index % 3),
        )
        .expect("failed to write source fixture");
    }
    let server = FriggMcpServer::new(
        FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
            .expect("workspace root must produce valid config"),
    );
    let workspace = server
        .runtime_state
        .workspace_registry
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .known_workspaces()
        .into_iter()
        .next()
        .expect("server should register workspace");
    server
        .adopt_workspace(&workspace, true)
        .expect("server should adopt known workspace");
    let concurrent_corpora = || {
        let start = std::sync::Barrier::new(8);
        std::thread::scope(|scope| {
            let requests = (0..8)
                .map(|_| {
                    scope.spawn(|| {
                        start.wait();
                        server
                            .collect_repository_symbol_corpora(Some(&workspace.repository_id))
                            .expect("symbol corpus collection should succeed")
                            .remove(0)
                    })
                })
                .collect::<Vec<_>>();
            requests
                .into_iter()
                .map(|request| request.join().expect("request should not panic"))
                .collect::<Vec<_>>()
        })
    };

    let first = concurrent_corpora();
    assert!(
        first.iter().all(|corpus| Arc::ptr_eq(corpus, &first[0])),
        "concurrent requests must not each hold their own corpus"
    );

    fs::write(
        workspace_root.join("src/file_0.rs"),
        "fn after_edit_with_another_length() {}\n",
    )
    .expect("failed to edit source fixture");
    for corpus in concurrent_corpora() {
        assert!(
            corpus
                .symbols_by_name()
                .named("after_edit_with_another_length")
                .next()
                .is_some(),
            "a request that arrives after an edit must see it"
        );
    }

    let _ = fs::remove_dir_all(workspace_root);
}

#[test]
fn symbol_corpus_outlives_index_runs_but_not_edits_that_keep_size_and_time() {
    let workspace_root = temp_workspace_root("symbol-corpus-reported-files");
    fs::create_dir_all(workspace_root.join("src"))
        .expect("failed to create workspace src directory");
    let edited = workspace_root.join("src/lib.rs");
    fs::write(&edited, "fn first() {}\n").expect("failed to write source fixture");
    fs::write(workspace_root.join("src/other.rs"), "fn other() {}\n")
        .expect("failed to write source fixture");
    let server = FriggMcpServer::new(
        FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
            .expect("workspace root must produce valid config"),
    );
    let workspace = server
        .known_workspaces()
        .into_iter()
        .next()
        .expect("server should register workspace");
    server
        .adopt_workspace(&workspace, true)
        .expect("server should adopt known workspace");
    let corpus = || {
        server
            .collect_repository_symbol_corpora(Some(&workspace.repository_id))
            .expect("symbol corpus should build")
            .remove(0)
    };
    let watcher_reports = |paths: Option<&[&str]>| {
        let paths = paths.map(|paths| {
            paths
                .iter()
                .map(|path| path.to_string())
                .collect::<Vec<_>>()
        });
        let change = paths.as_deref().map_or(
            RepositoryCacheInvalidation::Unknown,
            RepositoryCacheInvalidation::FilesChanged,
        );
        server.repository_cache_invalidation_callback()(&workspace.repository_id, change);
    };

    let before_index = corpus();
    let db_path = crate::storage::ensure_provenance_db_parent_dir(&workspace_root)
        .expect("storage path should resolve");
    Storage::new(&db_path)
        .initialize()
        .expect("storage should initialize");
    crate::indexer::index_repository_with_runtime_config(
        &before_index.runtime_repository_id,
        &workspace.root,
        &db_path,
        IndexMode::Full,
        &SemanticRuntimeConfig::default(),
        &SemanticRuntimeCredentials::default(),
    )
    .expect("index should succeed");
    for paths in [Some(&["src/lib.rs", "src/other.rs"][..]), Some(&[]), None] {
        watcher_reports(paths);
        assert!(
            Arc::ptr_eq(&corpus(), &before_index),
            "files with the same content must not cost a build: {paths:?}"
        );
    }

    // Detect edits even without a watcher report or a change in modification time.
    for (name, reported) in [
        ("quiet", None),
        ("again", Some(Some(&["src/lib.rs"][..]))),
        ("third", Some(Some(&["src"][..]))),
        ("forth", Some(None)),
    ] {
        let modified = fs::metadata(&edited)
            .and_then(|metadata| metadata.modified())
            .expect("fixture should have a modification time");
        fs::write(&edited, format!("fn {name}() {{}}\n")).expect("failed to edit fixture");
        fs::File::options()
            .write(true)
            .open(&edited)
            .and_then(|file| file.set_modified(modified))
            .expect("modification time should be restorable");
        if let Some(paths) = reported {
            watcher_reports(paths);
        }
        assert!(
            corpus().symbols_by_name().named(name).next().is_some(),
            "the edit must be seen: {reported:?}"
        );
    }

    let _ = fs::remove_dir_all(workspace_root);
}

#[test]
fn updated_symbol_corpus_equals_one_of_a_new_server_after_every_edit() {
    const FILES: [(&str, &[&str]); 15] = [
        ("README.md", &["# One\n", "# Two\n"]),
        ("src/a.rs", RUST),
        ("src/b.rs", RUST),
        ("src/deep/c.rs", RUST),
        ("app/Contract.php", PHP),
        ("app/Report.php", PHP),
        ("app/deep/Sender.php", PHP),
        ("resources/views/a.blade.php", BLADE),
        ("resources/views/components/flux/button.blade.php", BLADE),
        (
            "web/index.ts",
            &["export class Cart {}\n", "export function send() {}\n", ""],
        ),
        ("shop/cart.blood", BLOOD),
        ("shop/total.blood", BLOOD),
        ("bank/account.goose", GOOSE),
        ("bank/main.goose", GOOSE),
        (
            "src/ledger.rt",
            &[
                "pub struct Book; impl Book { fn read(&self) ensures { True } {} }",
                "mod inner { pub fn write() { prove! { read() }; } }",
                "",
            ],
        ),
    ];
    const RUST: &[&str] = &[
        "pub trait Send {}\npub struct Mail;\nimpl Send for Mail {}\n",
        "pub struct Mail;\nimpl Mail { fn send(&self) {} }\n#[cfg(test)]\nmod tests { fn check() {} }\n",
        "mod deep { pub fn send() {} pub fn SEND() {} }\n",
        "// nothing\n",
    ];
    const PHP: &[&str] = &[
        "<?php\nnamespace App;\ninterface Contract { public function send(): void; }\n",
        "<?php\nnamespace App;\nclass Report implements Contract { public function send(): void {} }\n",
        "<?php\nnamespace App\\Mail;\nclass Sender { public function send(): void {} public function SEND2() {} }\n",
        "<?php\n",
    ];
    const BLADE: &[&str] = &[
        "@extends('a')\n<flux:button />\n<livewire:cart />\n",
        "<x-slot:footer></x-slot:footer>\n",
        "",
    ];
    const BLOOD: &[&str] = &[
        "namespace shop;\n\npub struct Cart { items: i64 }\n",
        "namespace shop;\n\npub fn free() -> i64 { 0 }\npub fn Cart.total(c: Cart) -> i64 { 0 }\n",
        "namespace shop;\n\npub struct Cart { items: i64 }\npub fn Cart.total(c: Cart) -> i64 { 1 }\n",
        "namespace store;\n\npub struct Basket { items: i64 }\n",
    ];

    const GOOSE: &[&str] = &[
        "namespace bank;\nstruct Account { balance: i64 }\nfn total(a: Account&) -> i64 { a.balance }\n",
        "import account;\nfn main() { fn check() {} check(); }\nfn bank::open() {}\n",
        "// Only imports.\nimport .account;\nimport main from \"../bank\";\n",
        "namespace store;\nenum Status { Open, Closed }\n",
    ];

    let workspace_root = temp_workspace_root("symbol-corpus-updates");
    fs::create_dir_all(workspace_root.join(".git")).expect("failed to create Git marker");
    let corpus_of = |server: &FriggMcpServer| {
        let workspace = server
            .known_workspaces()
            .into_iter()
            .next()
            .expect("server should register workspace");
        server
            .adopt_workspace(&workspace, true)
            .expect("server should adopt known workspace");
        server
            .collect_repository_symbol_corpora(Some(&workspace.repository_id))
            .expect("symbol corpus should build")
            .remove(0)
    };
    let new_server = || {
        FriggMcpServer::new(
            FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
                .expect("workspace root must produce valid config"),
        )
    };
    let write = |path: &str, content: &[u8]| {
        let path = workspace_root.join(path);
        fs::create_dir_all(path.parent().expect("fixture has a parent"))
            .expect("failed to create fixture directory");
        fs::write(path, content).expect("failed to write fixture");
    };
    for (path, contents) in FILES {
        write(path, contents[0].as_bytes());
    }
    let server = new_server();
    let report = server.repository_cache_invalidation_callback();
    let repository_id = corpus_of(&server).repository_id.clone();

    let mut state = 7_u32;
    let mut random = |below: usize| {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 16) as usize % below
    };
    let (mut rust_facts, mut php_names, mut types_in_other_files, mut relations) = (0, 0, 0, 0);
    let mut held = Vec::new();
    for step in 0..300 {
        let mut edits = Vec::new();
        for _ in 0..1 + random(3) {
            let (path, contents) = FILES[random(FILES.len())];
            match random(12) {
                0..2 => {
                    let _ = fs::remove_file(workspace_root.join(path));
                    edits.push(path);
                }
                2 => {
                    let _ = fs::remove_dir_all(workspace_root.join("src/deep"));
                    edits.push("src/deep");
                }
                3 => {
                    write(path, &[0xff, 0xfe]);
                    edits.push(path);
                }
                _ => {
                    write(path, contents[random(contents.len())].as_bytes());
                    edits.push(path);
                }
            }
        }
        let reported = edits
            .iter()
            .map(|path| path.to_string())
            .collect::<Vec<_>>();
        let change = if step % 10 != 0 {
            RepositoryCacheInvalidation::FilesChanged(&reported)
        } else {
            RepositoryCacheInvalidation::Unknown
        };
        report(&repository_id, change);

        let updated = corpus_of(&server);
        let built = corpus_of(&new_server());
        relations += built.relations().relation_count();
        updated.relations();
        assert!(
            *updated == *built,
            "step {step}, edits {edits:?}: updated {updated:#?}, built {built:#?}"
        );
        rust_facts += built.rust_implementation_facts.len();
        php_names += built.positions_by_canonical_name.len();
        types_in_other_files += built
            .container_symbol_index_by_index
            .iter()
            .zip(&built.symbols)
            .filter(|(container, symbol)| {
                container.is_some_and(|container| built.symbols[container].path != symbol.path)
            })
            .count();
        // In-flight requests must retain an immutable corpus snapshot.
        if step % 7 == 0 {
            held.push((Arc::clone(&updated), (*updated).clone()));
        }
    }
    assert!(rust_facts > 0 && php_names > 0 && types_in_other_files > 0 && relations > 0);
    assert!(held.iter().all(|(shared, copy)| **shared == *copy));

    let _ = fs::remove_dir_all(workspace_root);
}

#[test]
fn symbol_corpus_from_stored_parse_results_equals_one_parsed_from_disk() {
    let workspace_root = temp_workspace_root("symbol-corpus-stored-facts");
    let files = [
        (
            "src/Alpha.php",
            "<?php\nnamespace App;\nclass Alpha { public function make(Gamma $g): Beta { return new Beta(); } }\n",
        ),
        ("src/Beta.php", "<?php\nnamespace App;\nclass Beta {}\n"),
        ("src/Gamma.php", "<?php\nnamespace App;\nclass Gamma {}\n"),
        (
            "resources/views/page.blade.php",
            "@extends('layout')\n@section('body')\n<x-card />\n@endsection\n",
        ),
        (
            "src/lib.rs",
            "pub trait Run { fn run(&self); }\npub struct Job;\nimpl Run for Job { fn run(&self) {} }\n",
        ),
    ];
    for (path, source) in files {
        let path = workspace_root.join(path);
        fs::create_dir_all(path.parent().expect("fixture should have a parent"))
            .expect("failed to create fixture directory");
        fs::write(path, source).expect("failed to write source fixture");
    }
    let config = FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
        .expect("workspace root must produce valid config");
    let corpus = || {
        let server = FriggMcpServer::new_with_runtime_options(config.clone(), false);
        let workspace = server
            .known_workspaces()
            .into_iter()
            .next()
            .expect("server should register workspace");
        server
            .adopt_workspace(&workspace, true)
            .expect("server should adopt known workspace");
        server
            .collect_repository_symbol_corpora(Some(&workspace.repository_id))
            .expect("symbol corpus should build")
            .remove(0)
    };

    let db_path = crate::storage::ensure_provenance_db_parent_dir(&workspace_root)
        .expect("storage path should resolve");
    Storage::new(&db_path)
        .initialize()
        .expect("storage should initialize");
    crate::indexer::index_repository_with_runtime_config(
        &corpus().runtime_repository_id,
        &workspace_root,
        &db_path,
        IndexMode::Full,
        &SemanticRuntimeConfig::default(),
        &SemanticRuntimeCredentials::default(),
    )
    .expect("index should succeed");
    // Preserve length to distinguish stale rows by content alone.
    fs::write(
        workspace_root.join("src/Gamma.php"),
        "<?php\nnamespace App;\nclass Delta {}\n",
    )
    .expect("failed to edit source fixture");

    let stored = corpus();
    let removed_rows = rusqlite::Connection::open(&db_path)
        .expect("storage should open")
        .execute("DELETE FROM source_facts", [])
        .expect("stored parse results should be removable");
    assert_eq!(removed_rows, files.len());
    let parsed = corpus();

    assert_eq!(stored.symbols_by_name().named("Delta").count(), 1);
    assert_eq!(stored.symbols_by_name().named("Gamma").count(), 0);
    assert!(!stored.php_evidence_by_relative_path.is_empty());
    assert!(!stored.blade_evidence_by_relative_path.is_empty());
    assert_eq!(stored.symbols, parsed.symbols);
    assert_eq!(
        stored.container_symbol_index_by_index,
        parsed.container_symbol_index_by_index
    );
    assert_eq!(stored.canonical_symbol_names, parsed.canonical_symbol_names);
    assert_eq!(
        stored.php_evidence_by_relative_path,
        parsed.php_evidence_by_relative_path
    );
    assert_eq!(
        stored.blade_evidence_by_relative_path,
        parsed.blade_evidence_by_relative_path
    );
    assert_eq!(
        stored.rust_symbol_context_by_index,
        parsed.rust_symbol_context_by_index
    );
    assert_eq!(
        stored.rust_implementation_facts,
        parsed.rust_implementation_facts
    );

    let _ = fs::remove_dir_all(workspace_root);
}

#[test]
fn navigation_rejects_line_past_eof_like_read_file_bounds() {
    let workspace_root = temp_workspace_root("navigation-line-past-eof");
    fs::create_dir_all(workspace_root.join("src"))
        .expect("failed to create workspace src directory");
    fs::write(
        workspace_root.join("src/lib.rs"),
        "fn helper() {}\n\nfn wrapper() {\n    helper();\n}\n",
    )
    .expect("failed to write source fixture");

    let server = FriggMcpServer::new(
        FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
            .expect("workspace root must produce valid config"),
    );
    let workspace = server
        .runtime_state
        .workspace_registry
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .known_workspaces()
        .into_iter()
        .next()
        .expect("server should register workspace");
    server
        .adopt_workspace(&workspace, true)
        .expect("server should adopt known workspace");
    let repository_id = workspace.repository_id.clone();
    let corpora = server
        .collect_repository_symbol_corpora(Some(&repository_id))
        .expect("symbol corpus collection should succeed");

    let past_eof_line = 11usize;
    let error = match FriggMcpServer::resolve_navigation_target(
        &corpora,
        None,
        Some("src/lib.rs"),
        Some(past_eof_line),
        Some(1),
        None,
    ) {
        Ok(_) => panic!("navigation should reject line numbers past EOF"),
        Err(error) => error,
    };

    assert_eq!(error.code, ErrorCode::INVALID_PARAMS);
    assert_eq!(error.message, "start_line is outside file bounds");
    assert_eq!(
        error
            .data
            .as_ref()
            .and_then(|value| value.get("start_line")),
        Some(&serde_json::Value::from(past_eof_line))
    );
    assert_eq!(
        error
            .data
            .as_ref()
            .and_then(|value| value.get("total_lines")),
        Some(&serde_json::Value::from(5))
    );

    let _ = fs::remove_dir_all(workspace_root);
}

#[test]
fn navigation_rejects_line_past_eof_for_ambiguous_corpus_path() {
    let workspace_root = temp_workspace_root("navigation-ambiguous-line-past-eof");
    let repo_a = workspace_root.join("repo-a");
    let repo_b = workspace_root.join("repo-b");
    for repo in [&repo_a, &repo_b] {
        fs::create_dir_all(repo.join("src")).expect("failed to create workspace src directory");
        fs::write(repo.join("src/lib.rs"), "fn helper() {}\n")
            .expect("failed to write source fixture");
    }

    let server = FriggMcpServer::new(
        FriggConfig::from_workspace_roots(vec![repo_a.clone(), repo_b.clone()])
            .expect("workspace roots must produce valid config"),
    );
    let workspaces = server
        .runtime_state
        .workspace_registry
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .known_workspaces();
    for workspace in &workspaces {
        server
            .adopt_workspace(workspace, true)
            .expect("server should adopt known workspace");
    }
    let corpora = server
        .collect_repository_symbol_corpora(None)
        .expect("symbol corpus collection should succeed");

    let past_eof_line = 5usize;
    let error = match FriggMcpServer::resolve_navigation_target(
        &corpora,
        None,
        Some("src/lib.rs"),
        Some(past_eof_line),
        Some(1),
        None,
    ) {
        Ok(_) => panic!("navigation should reject line numbers past EOF"),
        Err(error) => error,
    };

    assert_eq!(error.code, ErrorCode::INVALID_PARAMS);
    assert_eq!(error.message, "start_line is outside file bounds");
    assert_eq!(
        error
            .data
            .as_ref()
            .and_then(|value| value.get("start_line")),
        Some(&serde_json::Value::from(past_eof_line))
    );
    assert_eq!(
        error
            .data
            .as_ref()
            .and_then(|value| value.get("total_lines")),
        Some(&serde_json::Value::from(1))
    );

    let _ = fs::remove_dir_all(workspace_root);
}

#[test]
fn navigation_double_slash_path_resolves_same_as_single_slash() {
    let workspace_root = temp_workspace_root("navigation-double-slash");
    fs::create_dir_all(workspace_root.join("src"))
        .expect("failed to create workspace src directory");
    fs::write(
        workspace_root.join("src/lib.rs"),
        "fn helper() {}\n\nfn wrapper() {\n    helper();\n}\n",
    )
    .expect("failed to write source fixture");

    let server = FriggMcpServer::new(
        FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
            .expect("workspace root must produce valid config"),
    );
    let workspace = server
        .runtime_state
        .workspace_registry
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .known_workspaces()
        .into_iter()
        .next()
        .expect("server should register workspace");
    server
        .adopt_workspace(&workspace, true)
        .expect("server should adopt known workspace");
    let repository_id = workspace.repository_id.clone();
    let corpora = server
        .collect_repository_symbol_corpora(Some(&repository_id))
        .expect("symbol corpus collection should succeed");

    let single_slash = FriggMcpServer::resolve_navigation_target(
        &corpora,
        None,
        Some("src/lib.rs"),
        Some(4),
        Some(8),
        None,
    )
    .expect("single-slash location target resolution should succeed");
    let double_slash = FriggMcpServer::resolve_navigation_target(
        &corpora,
        None,
        Some("src//lib.rs"),
        Some(4),
        Some(8),
        None,
    )
    .expect("double-slash location target resolution should succeed");

    assert_eq!(double_slash.symbol_query, single_slash.symbol_query);
    assert_eq!(
        double_slash.resolution_source,
        single_slash.resolution_source
    );
    assert_eq!(double_slash.symbol_query, "helper");
    assert_eq!(double_slash.resolution_source, "location_token_rust");

    let _ = fs::remove_dir_all(workspace_root);
}

#[test]
fn location_navigation_prefers_token_under_cursor_before_enclosing_symbol() {
    let workspace_root = temp_workspace_root("location-token-resolution");
    fs::create_dir_all(workspace_root.join("src"))
        .expect("failed to create workspace src directory");
    fs::write(
        workspace_root.join("src/lib.rs"),
        "fn helper() {}\n\nfn wrapper() {\n    helper();\n}\n",
    )
    .expect("failed to write source fixture");

    let server = FriggMcpServer::new(
        FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
            .expect("workspace root must produce valid config"),
    );
    let workspace = server
        .runtime_state
        .workspace_registry
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .known_workspaces()
        .into_iter()
        .next()
        .expect("server should register workspace");
    server
        .adopt_workspace(&workspace, true)
        .expect("server should adopt known workspace");
    let repository_id = workspace.repository_id.clone();
    let corpora = server
        .collect_repository_symbol_corpora(Some(&repository_id))
        .expect("symbol corpus collection should succeed");
    let resolved = FriggMcpServer::resolve_navigation_target(
        &corpora,
        None,
        Some("src/lib.rs"),
        Some(4),
        Some(8),
        None,
    )
    .expect("location target resolution should succeed");

    assert_eq!(resolved.symbol_query, "helper");
    assert_eq!(resolved.resolution_source, "location_token_rust");

    let _ = fs::remove_dir_all(workspace_root);
}

#[test]
fn navigation_location_same_file_prefers_requested_path_for_non_rust_collisions() {
    let workspace_root = temp_workspace_root("location-same-file-non-rust");
    let src_root = workspace_root.join("src");
    fs::create_dir_all(&src_root).expect("failed to create workspace src directory");
    fs::write(src_root.join("a.ts"), "export function handle() {}\n")
        .expect("failed to write first handle fixture");
    let b_source = "export function handle() {}\n\nhandle();\n";
    fs::write(src_root.join("b.ts"), b_source).expect("failed to write second handle fixture");

    let server = FriggMcpServer::new(
        FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
            .expect("workspace root must produce valid config"),
    );
    let workspace = server
        .runtime_state
        .workspace_registry
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .known_workspaces()
        .into_iter()
        .next()
        .expect("server should register workspace");
    server
        .adopt_workspace(&workspace, true)
        .expect("server should adopt known workspace");
    let repository_id = workspace.repository_id.clone();
    let corpora = server
        .collect_repository_symbol_corpora(Some(&repository_id))
        .expect("symbol corpus collection should succeed");

    let handle_column = b_source.find("handle").expect("handle token should exist") + 1;
    let resolved = FriggMcpServer::resolve_navigation_target(
        &corpora,
        None,
        Some("src/b.ts"),
        Some(1),
        Some(handle_column),
        None,
    )
    .expect("location target resolution should succeed");

    assert_eq!(resolved.symbol_query, "handle");
    assert_eq!(resolved.resolution_source, "location_token");
    let NavigationTargetSelection::Resolved(target) = resolved.selection else {
        panic!("expected resolved navigation target");
    };
    assert_eq!(
        FriggMcpServer::relative_display_path(
            &target.candidate.root,
            &target.candidate.symbol.path
        ),
        "src/b.ts"
    );
    assert_eq!(target.candidate.symbol.line, 1);

    let _ = fs::remove_dir_all(workspace_root);
}

#[test]
fn call_hierarchy_availability_distinguishes_heuristic_and_unavailable_modes() {
    let no_precise = PreciseIngestStats::default();
    let unavailable =
        FriggMcpServer::call_hierarchy_availability(PreciseCoverageMode::None, &no_precise, 0, 0);
    assert_eq!(unavailable.status, "unavailable");
    assert_eq!(
        unavailable.reason.as_deref(),
        Some("no_scip_artifacts_discovered")
    );
    assert!(unavailable.precise_required_for_complete_results);

    let heuristic =
        FriggMcpServer::call_hierarchy_availability(PreciseCoverageMode::None, &no_precise, 0, 2);
    assert_eq!(heuristic.status, "heuristic");
    assert_eq!(
        heuristic.reason.as_deref(),
        Some("no_scip_artifacts_discovered")
    );
    assert!(heuristic.precise_required_for_complete_results);
}

#[test]
fn compact_navigation_presenters_strip_metadata_and_keep_handles() {
    let workspace_root = temp_workspace_root("compact-navigation-presenters");
    fs::create_dir_all(workspace_root.join("src")).expect("fixture src directory");
    fs::write(workspace_root.join("src/lib.rs"), "pub fn target() {}\n").expect("fixture source");
    let config =
        FriggConfig::from_workspace_roots(vec![workspace_root.clone()]).expect("fixture config");
    let server = FriggMcpServer::new_with_runtime_options(config, false);
    let workspace = server
        .runtime_state
        .workspace_registry
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .known_workspaces()
        .into_iter()
        .next()
        .expect("fixture workspace");
    server
        .adopt_workspace(&workspace, true)
        .expect("fixture workspace should attach");
    let repository_id = workspace.repository_id.clone();

    let (metadata, note) = compact_metadata_note();
    let references = server.present_find_references_response(
        FindReferencesResponse {
            total_matches: 1,
            completeness: FriggMcpServer::navigation_completeness(
                ResultUnit::Reference,
                1,
                Some(1),
                NavigationMode::HeuristicNoPrecise,
                false,
                None,
            ),
            matches: vec![reference_match(&repository_id)],
            result_handle: None,
            handle_scope: None,
            handle_expires: None,
            mode: NavigationMode::HeuristicNoPrecise,
            target_selection: None,
            metadata,
            note,
            recovery: RecoveryFields::default(),
        },
        None,
        &[],
    );
    let serialized = assert_compact_shape("find_references", &references);
    assert_eq!(references.total_matches, 1);
    assert_eq!(references.mode, NavigationMode::HeuristicNoPrecise);
    assert_eq!(references.matches[0].match_id.as_deref(), Some("nav:m1"));
    assert_compact_handle(
        &server,
        &references.result_handle,
        &repository_id,
        11,
        Some(7),
    );
    assert!(serialized.get("matches").is_some());

    let (metadata, note) = compact_metadata_note();
    let declarations = server.present_find_declarations_response(
        FindDeclarationsResponse {
            completeness: FriggMcpServer::navigation_completeness(
                ResultUnit::Declaration,
                1,
                Some(1),
                NavigationMode::PrecisePartial,
                false,
                None,
            ),
            matches: vec![navigation_location(&repository_id, 12, 4)],
            result_handle: None,
            mode: NavigationMode::PrecisePartial,
            target_selection: None,
            metadata,
            note,

            recovery: RecoveryFields::default(),
        },
        None,
        &[],
    );
    assert_compact_shape("find_declarations", &declarations);
    assert_eq!(declarations.mode, NavigationMode::PrecisePartial);
    assert_eq!(declarations.matches[0].match_id.as_deref(), Some("nav:m1"));
    assert_compact_handle(
        &server,
        &declarations.result_handle,
        &repository_id,
        12,
        Some(4),
    );

    let (metadata, note) = compact_metadata_note();
    let implementations = server.present_find_implementations_response(
        FindImplementationsResponse {
            completeness: FriggMcpServer::navigation_completeness(
                ResultUnit::Implementation,
                1,
                Some(1),
                NavigationMode::HeuristicNoPrecise,
                false,
                None,
            ),
            matches: vec![implementation_match(&repository_id)],
            result_handle: None,
            mode: NavigationMode::HeuristicNoPrecise,
            target_selection: None,
            metadata,
            note,

            recovery: RecoveryFields::default(),
        },
        None,
        &[],
    );
    assert_compact_shape("find_implementations", &implementations);
    assert_eq!(implementations.mode, NavigationMode::HeuristicNoPrecise);
    assert_eq!(
        implementations.matches[0].match_id.as_deref(),
        Some("nav:m1")
    );
    assert_compact_handle(
        &server,
        &implementations.result_handle,
        &repository_id,
        13,
        Some(5),
    );

    let availability = NavigationAvailability {
        status: "heuristic".to_owned(),
        reason: Some("fixture".to_owned()),
        precise_required_for_complete_results: true,
    };

    let (metadata, note) = compact_metadata_note();
    let incoming = server.present_incoming_calls_response(
        IncomingCallsResponse {
            completeness: FriggMcpServer::navigation_completeness(
                ResultUnit::IncomingCall,
                1,
                Some(1),
                NavigationMode::HeuristicNoPrecise,
                false,
                None,
            ),
            matches: vec![call_match(&repository_id, 17, 9, "calls")],
            result_handle: None,
            mode: NavigationMode::HeuristicNoPrecise,
            availability: Some(availability.clone()),
            target_selection: None,
            metadata,
            note,

            recovery: RecoveryFields::default(),
        },
        None,
        &[],
        None,
    );
    let serialized = assert_compact_shape("incoming_calls", &incoming);
    assert_eq!(incoming.matches[0].match_id.as_deref(), Some("nav:m1"));
    assert_eq!(
        incoming
            .availability
            .as_ref()
            .map(|value| value.status.as_str()),
        Some("heuristic")
    );
    assert_eq!(
        serialized
            .get("availability")
            .and_then(|value| value.get("status"))
            .and_then(Value::as_str),
        Some("heuristic")
    );
    assert_compact_handle(
        &server,
        &incoming.result_handle,
        &repository_id,
        17,
        Some(9),
    );

    let (metadata, note) = compact_metadata_note();
    let outgoing = server.present_outgoing_calls_response(
        OutgoingCallsResponse {
            completeness: FriggMcpServer::navigation_completeness(
                ResultUnit::OutgoingCall,
                1,
                Some(1),
                NavigationMode::HeuristicNoPrecise,
                false,
                None,
            ),
            matches: vec![call_match(&repository_id, 19, 3, "calls")],
            result_handle: None,
            mode: NavigationMode::HeuristicNoPrecise,
            availability: Some(availability),
            target_selection: None,
            metadata,
            note,

            trust: crate::mcp::types::NavigationEdgeTrust::Verified,
            trust_note: "bogus".to_owned(),
            recovery: RecoveryFields::default(),
        },
        None,
        &[],
    );
    let serialized = assert_compact_shape("outgoing_calls", &outgoing);
    assert_eq!(outgoing.matches[0].match_id.as_deref(), Some("nav:m1"));
    assert_eq!(
        serialized
            .get("availability")
            .and_then(|value| value.get("status"))
            .and_then(Value::as_str),
        Some("heuristic")
    );
    assert_eq!(
        serialized.get("trust").and_then(Value::as_str),
        Some("provisional"),
        "outgoing_calls compact must always expose trust=provisional"
    );
    assert!(
        serialized
            .get("trust_note")
            .and_then(Value::as_str)
            .is_some_and(|note| note.contains("provisional") && note.contains("read_file")),
        "outgoing_calls compact must keep always-on trust_note: {serialized:?}"
    );
    assert!(
        serialized.get("note").is_none(),
        "full-mode diagnostic note still stripped in compact"
    );
    assert_compact_handle(
        &server,
        &outgoing.result_handle,
        &repository_id,
        19,
        Some(3),
    );
    let _ = fs::remove_dir_all(workspace_root);
}

fn compact_metadata_note() -> (Option<crate::mcp::types::MetadataObject>, Option<String>) {
    FriggMcpServer::metadata_note_pair(serde_json::json!({ "diagnostic": true }))
}

fn assert_compact_shape<T: Serialize>(label: &str, response: &T) -> Value {
    let serialized = serde_json::to_value(response)
        .unwrap_or_else(|error| panic!("{label} should serialize: {error}"));
    assert!(
        serialized.get("metadata").is_none(),
        "{label} compact response should omit metadata"
    );
    assert!(
        serialized.get("note").is_none(),
        "{label} compact response should omit note"
    );
    assert!(
        serialized.get("result_handle").is_some(),
        "{label} compact response should keep result_handle"
    );
    serialized
}

fn assert_compact_handle(
    server: &FriggMcpServer,
    result_handle: &Option<String>,
    repository_id: &str,
    line: usize,
    column: Option<usize>,
) {
    let handle = result_handle
        .as_deref()
        .expect("compact presenter should return a result handle");
    let anchor = server
        .session_result_handle_match(handle, "nav:m1")
        .expect("compact presenter should store match nav:m1");
    assert_eq!(anchor.repository_id, repository_id);
    assert_eq!(anchor.path, "src/lib.rs");
    assert_eq!(anchor.line, line);
    assert_eq!(anchor.column, column);
}

fn reference_match(repository_id: &str) -> ReferenceMatch {
    ReferenceMatch {
        match_id: None,
        target_ref: None,
        stable_symbol_id: None,
        repository_id: repository_id.to_owned(),
        symbol: "target".to_owned(),
        path: "src/lib.rs".to_owned(),
        line: 11,
        column: 7,
        match_kind: ReferenceMatchKind::Reference,
        precision: Some("heuristic".to_owned()),
        fallback_reason: Some("fixture".to_owned()),
        container: None,
        signature: None,
        follow_up_structural: Vec::new(),
    }
}

fn navigation_location(repository_id: &str, line: usize, column: usize) -> NavigationLocation {
    NavigationLocation {
        match_id: None,
        target_ref: None,
        stable_symbol_id: None,
        symbol: "target".to_owned(),
        repository_id: repository_id.to_owned(),
        path: "src/lib.rs".to_owned(),
        line,
        column,
        kind: Some("function".to_owned()),
        container: None,
        signature: None,
        precision: Some("heuristic".to_owned()),
        follow_up_structural: Vec::new(),
    }
}

fn implementation_match(repository_id: &str) -> ImplementationMatch {
    ImplementationMatch {
        match_id: None,
        target_ref: None,
        stable_symbol_id: None,
        symbol: "target".to_owned(),
        kind: Some("function".to_owned()),
        repository_id: repository_id.to_owned(),
        path: "src/lib.rs".to_owned(),
        line: 13,
        column: 5,
        relation: Some("implementation".to_owned()),
        container: None,
        signature: None,
        precision: Some("heuristic".to_owned()),
        fallback_reason: Some("fixture".to_owned()),
        follow_up_structural: Vec::new(),
    }
}

fn call_match(
    repository_id: &str,
    line: usize,
    column: usize,
    relation: &str,
) -> CallHierarchyMatch {
    CallHierarchyMatch {
        match_id: None,
        target_ref: None,
        source_stable_symbol_id: None,
        target_stable_symbol_id: None,
        source_symbol: "caller".to_owned(),
        target_symbol: "target".to_owned(),
        repository_id: repository_id.to_owned(),
        path: "src/lib.rs".to_owned(),
        line,
        column,
        relation: relation.to_owned(),
        source_container: None,
        target_container: None,
        source_signature: None,
        target_signature: None,
        precision: Some("heuristic".to_owned()),
        call_path: Some("src/lib.rs".to_owned()),
        call_line: Some(line),
        call_column: Some(column),
        call_end_line: Some(line),
        call_end_column: Some(column + 4),
        enclosing_anonymous_callback: None,
        follow_up_structural: Vec::new(),
    }
}
