//! Symbol ranking, path scope, and search fallback when syntax trees are unavailable.

use super::*;
use frigg::mcp::types::{NextActionTarget, ZeroHitReason};

#[tokio::test]
async fn core_search_symbol_returns_tree_sitter_matches() {
    let server = server_for_fixture().await;
    let repository_id = public_repository_id(&server).await;
    let response = server
        .search_symbol(Parameters(SearchSymbolParams {
            query: "greeting".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            path_class: None,
            path_regex: None,
            limit: Some(20),
            continuation: None,
            response_mode: Some(ResponseMode::Full),
        }))
        .await
        .expect("search_symbol should succeed")
        .0;

    assert_eq!(response.matches.len(), 1);
    assert_eq!(response.matches[0].repository_id, repository_id);
    assert_eq!(response.matches[0].symbol, "greeting");
    assert_eq!(response.matches[0].kind, "function");
    assert_eq!(response.matches[0].path, "src/lib.rs");
    assert_eq!(response.matches[0].line, 1);
    assert!(response.matches[0].stable_symbol_id.is_some());

    let note = response
        .note
        .as_ref()
        .expect("search_symbol should emit deterministic note metadata");
    let note_json: serde_json::Value =
        serde_json::from_str(note).expect("search_symbol note should be valid JSON");
    assert_eq!(note_json["source"], "tree_sitter");
    assert_eq!(note_json["heuristic"], false);
}

#[tokio::test]
async fn core_search_symbol_defaults_to_compact_with_handles() {
    let server = server_for_fixture().await;
    let response = server
        .search_symbol(Parameters(SearchSymbolParams {
            query: "greeting".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            path_class: None,
            path_regex: None,
            limit: Some(20),
            continuation: None,
            response_mode: None,
        }))
        .await
        .expect("compact search_symbol should succeed")
        .0;

    assert!(
        response.metadata.is_some(),
        "compact search_symbol must retain required structured metadata"
    );
    assert!(response.note.is_none());
    assert!(
        response.result_handle.is_some(),
        "compact search_symbol should return a result handle"
    );
    assert!(
        response
            .matches
            .iter()
            .all(|matched| matched.match_id.is_some()),
        "compact search_symbol matches should expose match ids"
    );
    assert!(
        response
            .matches
            .iter()
            .all(|matched| matched.target_ref.is_some()),
        "every handle-bound symbol row should publish its executable target_ref"
    );
}

#[tokio::test]
async fn search_symbol_preserves_exact_case_prefix_and_infix_rank_order() {
    let workspace_root = temp_workspace_root("search-symbol-rank-order");
    let src_root = workspace_root.join("src");
    fs::create_dir_all(&src_root).expect("failed to create temporary fixture");
    // Put all matching names beyond the first 4,096-name block.
    let many = (0..4_100).map(|number| format!("fn filler_{number}() {{}}\n"));
    fs::write(src_root.join("filler.rs"), many.collect::<String>())
        .expect("failed to seed temporary fixture source");
    fs::write(
        src_root.join("lib.rs"),
        "pub fn target_first() {}\n\
         pub fn target() {}\n\
         pub fn Target() {}\n\
         pub fn target_prefix() {}\n\
         pub fn other_target() {}\n\
         pub fn otherTarget() {}\n",
    )
    .expect("failed to seed temporary fixture source");
    seed_manifest_snapshot(
        &workspace_root,
        "repo-001",
        "snapshot-001",
        &["src/filler.rs", "src/lib.rs"],
    );
    let server = server_for_workspace_root(&workspace_root).await;

    let response = server
        .search_symbol(Parameters(SearchSymbolParams {
            query: "target".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            path_class: None,
            path_regex: None,
            limit: Some(20),
            continuation: None,
            response_mode: Some(ResponseMode::Full),
        }))
        .await
        .expect("search_symbol should succeed")
        .0;

    let symbols = response
        .matches
        .iter()
        .map(|matched| matched.symbol.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        symbols,
        vec![
            "target",
            "Target",
            "target_first",
            "target_prefix",
            "other_target",
            "otherTarget"
        ]
    );

    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn search_symbol_pages_the_full_deterministic_symbol_set_with_v2_continuation() {
    let workspace_root = temp_workspace_root("search-symbol-completeness-pages");
    let src_root = workspace_root.join("src");
    fs::create_dir_all(&src_root).expect("failed to create temporary fixture");
    fs::write(
        src_root.join("lib.rs"),
        "pub fn target() {}\n\
         pub fn Target() {}\n\
         pub fn target_prefix() {}\n\
         pub fn other_target() {}\n",
    )
    .expect("failed to seed temporary fixture source");
    let server = server_for_workspace_root(&workspace_root).await;

    let unbounded = server
        .search_symbol(Parameters(SearchSymbolParams {
            query: "target".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            path_class: None,
            path_regex: None,
            limit: Some(20),
            continuation: None,
            response_mode: Some(ResponseMode::Full),
        }))
        .await
        .expect("unbounded symbol lookup should succeed")
        .0;
    assert_eq!(unbounded.completeness.total, Some(4));
    assert!(unbounded.completeness.complete);

    let first = server
        .search_symbol(Parameters(SearchSymbolParams {
            query: "target".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            path_class: None,
            path_regex: None,
            limit: Some(2),
            continuation: None,
            response_mode: Some(ResponseMode::Compact),
        }))
        .await
        .expect("first symbol page should succeed")
        .0;
    assert_eq!(first.completeness.returned, 2);
    assert_eq!(first.completeness.total, Some(4));
    assert!(first.completeness.truncated);
    let continuation = first
        .completeness
        .continuation
        .clone()
        .expect("truncated exact symbol page should continue");

    assert!(
        server
            .search_symbol(Parameters(SearchSymbolParams {
                query: "other_target".to_owned(),
                repository_id: Some("repo-001".to_owned()),
                path_class: None,
                path_regex: None,
                limit: Some(2),
                continuation: Some(continuation.clone()),
                response_mode: Some(ResponseMode::Compact),
            }))
            .await
            .is_err(),
        "a v2 symbol continuation must reject a changed normalized request"
    );

    let second = server
        .search_symbol(Parameters(SearchSymbolParams {
            query: "target".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            path_class: None,
            path_regex: None,
            limit: Some(2),
            continuation: Some(continuation),
            response_mode: Some(ResponseMode::Compact),
        }))
        .await
        .expect("second symbol page should succeed")
        .0;
    assert_eq!(second.completeness.total, Some(4));
    assert!(second.completeness.complete);
    assert!(!second.completeness.truncated);
    assert_eq!(
        first
            .matches
            .iter()
            .chain(second.matches.iter())
            .map(|matched| matched.symbol.as_str())
            .collect::<Vec<_>>(),
        unbounded
            .matches
            .iter()
            .map(|matched| matched.symbol.as_str())
            .collect::<Vec<_>>(),
    );

    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn search_symbol_rejects_stale_v2_continuation_after_snapshot_change() {
    let workspace_root = temp_workspace_root("search-symbol-stale-continuation");
    let src_root = workspace_root.join("src");
    fs::create_dir_all(&src_root).expect("failed to create temporary fixture");
    let source_path = src_root.join("lib.rs");
    fs::write(
        &source_path,
        "pub fn target_one() {}\npub fn target_two() {}\n",
    )
    .expect("failed to seed temporary fixture source");
    seed_manifest_snapshot(&workspace_root, "repo-001", "snapshot-001", &["src/lib.rs"]);
    let server = server_for_workspace_root(&workspace_root).await;
    let first = server
        .search_symbol(Parameters(SearchSymbolParams {
            query: "target".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            path_class: None,
            path_regex: None,
            limit: Some(1),
            continuation: None,
            response_mode: Some(ResponseMode::Compact),
        }))
        .await
        .expect("first symbol page should succeed")
        .0;
    let continuation = first
        .completeness
        .continuation
        .expect("first page should continue");
    rewrite_file_with_new_mtime(
        &source_path,
        "pub fn target_one() {}\npub fn target_three() {}\n",
    );
    assert!(
        server
            .search_symbol(Parameters(SearchSymbolParams {
                query: "target".to_owned(),
                repository_id: Some("repo-001".to_owned()),
                path_class: None,
                path_regex: None,
                limit: Some(1),
                continuation: Some(continuation),
                response_mode: Some(ResponseMode::Compact),
            }))
            .await
            .is_err(),
        "a changed snapshot must stale a symbol continuation"
    );
    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn search_symbol_zero_limit_never_issues_a_non_progressing_continuation() {
    let workspace_root = temp_workspace_root("search-symbol-zero-limit");
    let src_root = workspace_root.join("src");
    fs::create_dir_all(&src_root).expect("failed to create temporary fixture");
    fs::write(src_root.join("lib.rs"), "pub fn target() {}\n")
        .expect("failed to seed temporary fixture source");
    seed_manifest_snapshot(&workspace_root, "repo-001", "snapshot-001", &["src/lib.rs"]);
    let server = server_for_workspace_root(&workspace_root).await;
    let response = server
        .search_symbol(Parameters(SearchSymbolParams {
            query: "target".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            path_class: None,
            path_regex: None,
            limit: Some(0),
            continuation: None,
            response_mode: Some(ResponseMode::Compact),
        }))
        .await
        .expect("zero-limit symbol lookup should succeed")
        .0;
    assert!(response.matches.is_empty());
    assert!(response.completeness.truncated);
    assert!(response.completeness.continuation.is_none());
    assert_eq!(response.recovery.zero_hit_reason, None);
    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn search_hybrid_declares_ranked_discovery_incompleteness_and_top_k() {
    let workspace_root = temp_workspace_root("search-hybrid-completeness");
    let src_root = workspace_root.join("src");
    fs::create_dir_all(&src_root).expect("failed to create temporary fixture");
    fs::write(
        src_root.join("lib.rs"),
        "pub fn target() {}\n\
         pub fn target_one() {}\n\
         pub fn target_two() {}\n",
    )
    .expect("failed to seed temporary fixture source");
    let server = server_for_workspace_root(&workspace_root).await;

    let response = server
        .search_hybrid(Parameters(SearchHybridParams {
            query: "target".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            language: Some("rust".to_owned()),
            limit: Some(1),
            weights: None,
            semantic: Some(false),
            response_mode: Some(ResponseMode::Compact),
            include_context_efficiency: None,
        }))
        .await
        .expect("hybrid lookup should succeed")
        .0;
    assert_eq!(response.completeness.total, None);
    assert!(!response.completeness.complete);
    assert!(
        response
            .completeness
            .incomplete_reasons
            .contains(&frigg::mcp::types::ResultIncompleteReason::RankedDiscovery)
    );
    assert!(response.completeness.truncated);
    assert!(
        response
            .completeness
            .truncation_reasons
            .contains(&frigg::mcp::types::ResultTruncationReason::TopKLimit)
    );
    assert!(response.completeness.continuation.is_none());

    cleanup_workspace_root(&workspace_root);
}

/// One file can consume the four-hits-per-row ranking budget. Configuration queries
/// also reserve space for path matches, leaving fewer text hits to rank.
#[tokio::test]
async fn search_hybrid_fills_empty_rows_with_the_other_files_it_found() {
    let workspace_root = temp_workspace_root("search-hybrid-empty-rows");
    let src_root = workspace_root.join("src");
    fs::create_dir_all(&src_root).expect("failed to create temporary fixture");
    let client = "<?php\nclass Client {}\n".to_owned() + &"// session\n".repeat(80);
    fs::write(src_root.join("Client.php"), client)
        .expect("failed to seed the file with many matches");
    fs::write(workspace_root.join("composer.json"), "{}\n")
        .expect("failed to seed a file that only its path finds");
    for part in 0..30 {
        fs::write(
            src_root.join(format!("Part{part}.php")),
            format!("<?php\nclass Part{part} extends Client {{}} // session\n"),
        )
        .expect("failed to seed a file with one match");
    }
    let server = server_for_workspace_root(&workspace_root).await;

    for (query, first_file) in [
        ("session handling", "src/Client.php"),
        ("session build configuration", "composer.json"),
    ] {
        let response = server
            .search_hybrid(Parameters(SearchHybridParams {
                query: query.to_owned(),
                repository_id: Some("repo-001".to_owned()),
                language: None,
                limit: Some(20),
                weights: None,
                semantic: Some(false),
                response_mode: Some(ResponseMode::Compact),
                include_context_efficiency: None,
            }))
            .await
            .expect("hybrid lookup should succeed")
            .0;
        let files = response.matches.iter().map(|found| found.path.as_str());
        let mut files = files.collect::<Vec<_>>();
        assert_eq!(files[0], first_file, "{query}");
        files.sort_unstable();
        files.dedup();
        assert_eq!(files.len(), 20, "{query}");
    }

    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn search_symbol_returns_blade_symbols_from_runtime_corpus() {
    let workspace_root = temp_workspace_root("search-symbol-blade");
    let blade_root = workspace_root.join("resources/views/components/dashboard");
    fs::create_dir_all(&blade_root).expect("failed to create temporary blade fixture");
    fs::write(
        blade_root.join("panel.blade.php"),
        "@section('hero')\n\
         @props(['title' => 'Dashboard'])\n\
         <x-slot:icon />\n\
         <livewire:orders.table />\n",
    )
    .expect("failed to seed temporary blade fixture");
    let server = server_for_workspace_root(&workspace_root).await;

    let response = server
        .search_symbol(Parameters(SearchSymbolParams {
            query: "dashboard.panel".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            // Blade views classify as support; opt in past runtime-first default.
            path_class: Some(SearchSymbolPathClass::Support),
            path_regex: None,
            limit: Some(20),
            continuation: None,
            response_mode: Some(ResponseMode::Full),
        }))
        .await
        .expect("search_symbol should return blade component matches")
        .0;

    assert!(
        response
            .matches
            .iter()
            .any(|matched| matched.symbol == "dashboard.panel" && matched.kind == "component")
    );
    assert!(
        response
            .matches
            .iter()
            .all(|matched| matched.path == "resources/views/components/dashboard/panel.blade.php")
    );

    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn search_symbol_returns_typescript_symbols_from_runtime_corpus() {
    let workspace_root = temp_workspace_root("search-symbol-typescript");
    let src_root = workspace_root.join("src");
    fs::create_dir_all(&src_root).expect("failed to create temporary typescript fixture");
    fs::write(
        src_root.join("App.tsx"),
        "type Props = {};\n\
         export class DashboardCard {\n\
             title: string;\n\
             render(_props: Props) { return <Card />; }\n\
         }\n",
    )
    .expect("failed to seed temporary typescript fixture");
    let server = server_for_workspace_root(&workspace_root).await;

    let response = server
        .search_symbol(Parameters(SearchSymbolParams {
            query: "DashboardCard".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            path_class: None,
            path_regex: None,
            limit: Some(20),
            continuation: None,
            response_mode: Some(ResponseMode::Full),
        }))
        .await
        .expect("search_symbol should return typescript matches")
        .0;

    assert!(
        response
            .matches
            .iter()
            .any(|matched| matched.symbol == "DashboardCard" && matched.kind == "class")
    );
    assert!(
        response
            .matches
            .iter()
            .all(|matched| matched.path == "src/App.tsx")
    );

    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn search_symbol_returns_python_symbols_from_runtime_corpus() {
    let workspace_root = temp_workspace_root("search-symbol-python");
    let src_root = workspace_root.join("src");
    fs::create_dir_all(&src_root).expect("failed to create temporary python fixture");
    fs::write(
        src_root.join("app.py"),
        concat!(
            "type Alias = str\n",
            "class Service:\n",
            "    def run(self) -> Alias:\n",
            "        return \"ok\"\n",
        ),
    )
    .expect("failed to seed temporary python fixture");
    let server = server_for_workspace_root(&workspace_root).await;

    let response = server
        .search_symbol(Parameters(SearchSymbolParams {
            query: "Service".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            path_class: None,
            path_regex: None,
            limit: Some(20),
            continuation: None,
            response_mode: Some(ResponseMode::Full),
        }))
        .await
        .expect("search_symbol should return python matches")
        .0;

    assert!(
        response
            .matches
            .iter()
            .any(|matched| matched.symbol == "Service" && matched.kind == "class")
    );
    assert!(
        response
            .matches
            .iter()
            .all(|matched| matched.path == "src/app.py")
    );

    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn search_symbol_returns_additional_language_symbols_from_runtime_corpus() {
    let workspace_root = temp_workspace_root("search-symbol-additional-languages");
    let src_root = workspace_root.join("src");
    fs::create_dir_all(&src_root).expect("failed to create temporary multi-language fixture");
    fs::write(
        src_root.join("main.go"),
        concat!(
            "package main\n",
            "type GoService struct{}\n",
            "func goHelper() string { return \"ok\" }\n",
        ),
    )
    .expect("failed to seed temporary go fixture");
    fs::write(
        src_root.join("Main.kt"),
        concat!(
            "class KotlinService\n",
            "fun kotlinHelper(): String = \"ok\"\n",
        ),
    )
    .expect("failed to seed temporary kotlin fixture");
    fs::write(
        src_root.join("Main.java"),
        concat!(
            "class JavaService {\n",
            "    String javaHelper() { return \"ok\"; }\n",
            "}\n",
        ),
    )
    .expect("failed to seed temporary java fixture");
    fs::write(
        src_root.join("init.lua"),
        concat!("function luaRun()\n", "    return \"ok\"\n", "end\n",),
    )
    .expect("failed to seed temporary lua fixture");
    fs::write(
        src_root.join("app.nim"),
        concat!("proc nimHelper(): string =\n", "  \"ok\"\n",),
    )
    .expect("failed to seed temporary nim fixture");
    fs::write(
        src_root.join("main.roc"),
        concat!("UserId := U64\n", "rocGreet = |name| name\n",),
    )
    .expect("failed to seed temporary roc fixture");
    let server = server_for_workspace_root(&workspace_root).await;

    for (query, expected_kind, expected_path) in [
        ("GoService", "struct", "src/main.go"),
        ("KotlinService", "class", "src/Main.kt"),
        ("JavaService", "class", "src/Main.java"),
        ("luaRun", "function", "src/init.lua"),
        ("nimHelper", "function", "src/app.nim"),
        ("rocGreet", "function", "src/main.roc"),
    ] {
        let response = server
            .search_symbol(Parameters(SearchSymbolParams {
                query: query.to_owned(),
                repository_id: Some("repo-001".to_owned()),
                path_class: None,
                path_regex: None,
                limit: Some(20),
                continuation: None,
                response_mode: Some(ResponseMode::Full),
            }))
            .await
            .expect("search_symbol should return baseline-language matches")
            .0;

        assert!(
            response.matches.iter().any(|matched| {
                matched.symbol == query
                    && matched.kind == expected_kind
                    && matched.path == expected_path
            }),
            "expected {query} {expected_kind} match in {expected_path}, got {:?}",
            response
                .matches
                .iter()
                .map(|matched| (&matched.symbol, &matched.kind, &matched.path))
                .collect::<Vec<_>>()
        );
    }

    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn search_symbol_resolves_php_canonical_queries() {
    let workspace_root = temp_workspace_root("search-symbol-php-canonical");
    let src_root = workspace_root.join("src");
    fs::create_dir_all(&src_root).expect("failed to create temporary fixture");
    fs::write(
        src_root.join("OrderHandler.php"),
        "<?php\n\
         namespace App\\Handlers;\n\
         class OrderHandler {\n\
             public function handle(): void {}\n\
         }\n",
    )
    .expect("failed to seed temporary fixture source");
    fs::write(src_root.join("empty.php"), "<?php\nnamespace App\\Empty;\n")
        .expect("failed to seed temporary fixture source");
    let server = server_for_workspace_root(&workspace_root).await;

    let class_response = server
        .search_symbol(Parameters(SearchSymbolParams {
            query: "App\\Handlers\\OrderHandler".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            path_class: None,
            path_regex: None,
            limit: Some(20),
            continuation: None,
            response_mode: Some(ResponseMode::Full),
        }))
        .await
        .expect("search_symbol should resolve canonical php class queries")
        .0;
    assert!(
        class_response.matches.iter().any(|matched| {
            matched.symbol == "OrderHandler"
                && matched.kind == "class"
                && matched.path == "src/OrderHandler.php"
        }),
        "expected canonical class query to resolve class symbol"
    );

    let method_response = server
        .search_symbol(Parameters(SearchSymbolParams {
            query: "App\\Handlers\\OrderHandler::handle".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            path_class: None,
            path_regex: None,
            limit: Some(20),
            continuation: None,
            response_mode: Some(ResponseMode::Full),
        }))
        .await
        .expect("search_symbol should resolve canonical php member queries")
        .0;
    assert!(
        method_response.matches.iter().any(|matched| {
            matched.symbol == "handle"
                && matched.kind == "method"
                && matched.path == "src/OrderHandler.php"
        }),
        "expected canonical member query to resolve method symbol"
    );
    let method_match = method_response
        .matches
        .iter()
        .find(|matched| {
            matched.symbol == "handle"
                && matched.kind == "method"
                && matched.path == "src/OrderHandler.php"
        })
        .expect("expected canonical member row");
    assert!(method_match.stable_symbol_id.is_some());
    assert_eq!(method_match.container.as_deref(), Some("OrderHandler"));
    assert!(method_match.signature.is_some());

    // Matching a PHP namespace by both short and qualified name must not duplicate it.
    let namespace_response = server
        .search_symbol(Parameters(SearchSymbolParams {
            query: "App\\Empty".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            path_class: None,
            path_regex: None,
            limit: Some(20),
            continuation: None,
            response_mode: Some(ResponseMode::Full),
        }))
        .await
        .expect("search_symbol should resolve php namespaces")
        .0;
    assert_eq!(namespace_response.matches.len(), 1);

    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn search_symbol_defaults_to_runtime_path_class() {
    let workspace_root = temp_workspace_root("search-symbol-runtime-default");
    fs::create_dir_all(workspace_root.join("src")).expect("failed to create src fixture");
    fs::create_dir_all(workspace_root.join("tests")).expect("failed to create tests fixture");
    fs::create_dir_all(workspace_root.join("benches")).expect("failed to create benches fixture");
    fs::write(workspace_root.join("src/lib.rs"), "pub fn run() {}\n")
        .expect("failed to write runtime symbol fixture");
    fs::write(workspace_root.join("tests/support.rs"), "pub fn run() {}\n")
        .expect("failed to write tests symbol fixture");
    fs::write(workspace_root.join("benches/bench.rs"), "pub fn run() {}\n")
        .expect("failed to write bench symbol fixture");

    let server = server_for_workspace_root(&workspace_root).await;
    let default_response = server
        .search_symbol(Parameters(SearchSymbolParams {
            query: "run".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            path_class: None,
            path_regex: None,
            limit: Some(20),
            continuation: None,
            response_mode: Some(ResponseMode::Full),
        }))
        .await
        .expect("default search_symbol should succeed")
        .0;

    let default_paths = default_response
        .matches
        .iter()
        .map(|matched| matched.path.as_str())
        .collect::<Vec<_>>();
    assert_eq!(default_paths, vec!["src/lib.rs"]);
    assert!(
        default_response
            .matches
            .iter()
            .all(|matched| matched.column.is_some() && matched.excerpt.is_some()),
        "symbol rows should expose column and excerpt when indexed"
    );

    let any_response = server
        .search_symbol(Parameters(SearchSymbolParams {
            query: "run".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            path_class: Some(SearchSymbolPathClass::Any),
            path_regex: None,
            limit: Some(20),
            continuation: None,
            response_mode: Some(ResponseMode::Full),
        }))
        .await
        .expect("path_class=any search_symbol should succeed")
        .0;

    let paths = any_response
        .matches
        .iter()
        .map(|matched| matched.path.as_str())
        .collect::<Vec<_>>();
    assert_eq!(paths[0], "src/lib.rs");
    assert!(paths.contains(&"tests/support.rs"));
    assert!(paths.contains(&"benches/bench.rs"));
    assert!(
        any_response
            .matches
            .iter()
            .all(|matched| matched.stable_symbol_id.is_some()),
        "search_symbol should expose stable ids for ambiguous exact-name matches"
    );

    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn search_symbol_looks_everywhere_when_runtime_code_has_no_match() {
    let workspace_root = temp_workspace_root("search-symbol-everywhere");
    for (path, source) in [
        ("src/lib.rs", "pub fn run() {}\n"),
        ("pkg/store_test.go", "package pkg\n\nfunc OpenStore() {}\n"),
        ("tests/store.rs", "fn open_store() {}\nfn openstore() {}\n"),
    ] {
        let path = workspace_root.join(path);
        fs::create_dir_all(path.parent().expect("fixture should have a parent"))
            .expect("failed to create temporary fixture");
        fs::write(path, source).expect("failed to seed temporary fixture source");
    }
    let server = server_for_workspace_root(&workspace_root).await;
    let search = async |params: SearchSymbolParams| {
        let params = SearchSymbolParams {
            response_mode: Some(ResponseMode::Full),
            ..params
        };
        let response = server.search_symbol(Parameters(params)).await;
        response.expect("search_symbol should succeed").0
    };
    let paths = |response: &SearchSymbolResponse| {
        let matches = response.matches.iter();
        matches
            .map(|matched| matched.path.clone())
            .collect::<Vec<_>>()
    };
    let open_store = || SearchSymbolParams {
        query: "OpenStore".to_owned(),
        ..Default::default()
    };

    let found = search(open_store()).await;
    assert_eq!(paths(&found), ["pkg/store_test.go", "tests/store.rs"]);
    let metadata = serde_json::to_value(found.metadata).expect("metadata is JSON");
    assert_eq!(metadata["path_class"], "any");

    // Continuations retain the widened scope across pages.
    let first = search(SearchSymbolParams {
        limit: Some(1),
        ..open_store()
    });
    let first = first.await;
    assert_eq!(paths(&first), ["pkg/store_test.go"]);
    let second = search(SearchSymbolParams {
        limit: Some(1),
        continuation: first.completeness.continuation,
        ..open_store()
    });
    assert_eq!(paths(&second.await), ["tests/store.rs"]);

    let in_tests = search(SearchSymbolParams {
        path_regex: Some("^tests/".to_owned()),
        ..open_store()
    });
    assert_eq!(paths(&in_tests.await), ["tests/store.rs"]);

    // An explicit runtime filter disables widening even on a miss.
    let runtime = search(SearchSymbolParams {
        path_class: Some(SearchSymbolPathClass::Runtime),
        ..open_store()
    });
    let runtime = runtime.await;
    assert!(runtime.matches.is_empty());
    assert_eq!(
        runtime.recovery.zero_hit_reason,
        Some(ZeroHitReason::ScopeExcludedAllCandidates)
    );
    assert!(runtime.recovery.next_actions.iter().any(|action| {
        matches!(&action.target, NextActionTarget::SearchSymbol(params)
            if params.path_class == Some(SearchSymbolPathClass::Any))
    }));
    let scope = runtime.recovery.scope.expect("the answer names its scope");
    assert_eq!(scope.path_class.as_deref(), Some("runtime"));

    // After searching all classes, recovery should not suggest widening again.
    let missing = search(SearchSymbolParams {
        query: "CloseStore".to_owned(),
        ..Default::default()
    });
    let recovery = serde_json::to_value(missing.await.recovery).expect("recovery is JSON");
    let next_actions = recovery["next_actions"].as_array();
    let next_actions = next_actions
        .expect("a miss suggests what to do next")
        .iter();
    let tools = next_actions.map(|action| action["tool"].as_str());
    let tools = tools.collect::<Vec<_>>();
    assert_eq!(tools, [Some("workspace"), Some("search_text")]);

    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn search_symbol_only_blames_scope_when_it_excluded_a_matching_name() {
    let server = server_for_fixture().await;
    for (path_class, path_regex) in [
        (Some(SearchSymbolPathClass::Runtime), None),
        (Some(SearchSymbolPathClass::Project), None),
        (Some(SearchSymbolPathClass::Any), None),
        (None, Some("^tests/")),
        (Some(SearchSymbolPathClass::Runtime), Some("^tests/")),
    ] {
        let missing = server
            .search_symbol(Parameters(SearchSymbolParams {
                query: "AbsentSymbolInFixture".to_owned(),
                path_class,
                path_regex: path_regex.map(str::to_owned),
                ..Default::default()
            }))
            .await
            .expect("scoped symbol lookup")
            .0;
        assert_eq!(missing.completeness.total, Some(0));
        assert_eq!(
            missing.recovery.zero_hit_reason,
            Some(ZeroHitReason::IndexedSearchComplete)
        );
        let scope = missing.recovery.scope.expect("scope echo");
        assert_eq!(
            scope.path_class.as_deref(),
            path_class.map(SearchSymbolPathClass::as_str)
        );
        assert_eq!(scope.path_regex.as_deref(), path_regex);
        assert!(
            missing
                .recovery
                .next_actions
                .iter()
                .all(|action| { !matches!(&action.target, NextActionTarget::SearchSymbol(_)) })
        );
    }

    // Even after the path class widens, the regex excludes the infix hit `greeting` in `src/lib.rs`.
    let excluded = server
        .search_symbol(Parameters(SearchSymbolParams {
            query: "reetin".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            path_regex: Some("^tests/".to_owned()),
            ..Default::default()
        }))
        .await
        .expect("filtered symbol lookup")
        .0;
    assert_eq!(excluded.completeness.total, Some(0));
    assert_eq!(
        excluded.recovery.zero_hit_reason,
        Some(ZeroHitReason::ScopeExcludedAllCandidates)
    );
    let actions = &excluded.recovery.next_actions;
    assert!(
        matches!(&actions[0].target, NextActionTarget::SearchText(params)
        if params.query == "reetin" && params.word == Some(true)
            && params.repository_id.as_deref() == Some("repo-001")
            && params.path_regex.as_deref() == Some("^tests/"))
    );
    assert!(actions.iter().any(|action| matches!(&action.target,
        NextActionTarget::SearchText(params) if params.path_regex.is_none())));
}

#[tokio::test]
async fn search_symbol_runtime_queries_filter_inline_rust_test_symbols() {
    let workspace_root = temp_workspace_root("search-symbol-inline-rust-tests");
    fs::create_dir_all(workspace_root.join("src")).expect("failed to create src fixture");
    fs::write(
        workspace_root.join("src/simulator.rs"),
        "pub struct Simulator;\n\
         impl Simulator { pub fn run(&self) {} }\n\
         #[cfg(test)]\n\
         mod tests {\n\
             fn simulator_smoke() {}\n\
         }\n",
    )
    .expect("failed to write rust fixture");

    let server = server_for_workspace_root(&workspace_root).await;
    let runtime_response = server
        .search_symbol(Parameters(SearchSymbolParams {
            query: "simulator".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            path_class: Some(SearchSymbolPathClass::Runtime),
            path_regex: Some("^src/".to_owned()),
            limit: Some(20),
            continuation: None,
            response_mode: Some(ResponseMode::Full),
        }))
        .await
        .expect("search_symbol should succeed")
        .0;

    assert!(
        runtime_response
            .matches
            .iter()
            .all(|matched| matched.symbol != "simulator_smoke"),
        "runtime-filtered symbol search should exclude inline test symbols: {:?}",
        runtime_response
            .matches
            .iter()
            .map(|matched| matched.symbol.clone())
            .collect::<Vec<_>>()
    );
    assert!(
        runtime_response
            .matches
            .iter()
            .any(|matched| matched.symbol == "Simulator" && matched.kind == "struct")
    );
    assert!(runtime_response.matches.iter().any(|matched| {
        matched.kind == "impl" && matched.excerpt.as_deref() == Some("impl Simulator")
    }));

    let broad_response = server
        .search_symbol(Parameters(SearchSymbolParams {
            query: "simulator".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            // Opt out of runtime-first default to include inline test symbols.
            path_class: Some(SearchSymbolPathClass::Any),
            path_regex: Some("^src/".to_owned()),
            limit: Some(20),
            continuation: None,
            response_mode: Some(ResponseMode::Full),
        }))
        .await
        .expect("broad search_symbol should succeed")
        .0;

    let symbols = broad_response
        .matches
        .iter()
        .map(|matched| matched.symbol.as_str())
        .collect::<Vec<_>>();
    let simulator_index = symbols
        .iter()
        .position(|symbol| *symbol == "Simulator")
        .expect("runtime symbol should be present");
    let smoke_index = symbols
        .iter()
        .position(|symbol| *symbol == "simulator_smoke")
        .expect("inline test symbol should still be present in broad results");
    assert!(
        simulator_index < smoke_index,
        "runtime symbols should outrank inline test symbols: {:?}",
        symbols
    );
    let smoke = &broad_response.matches[smoke_index];
    assert_eq!(smoke.path_class.as_deref(), Some("support"));
    let support = server
        .search_symbol(Parameters(SearchSymbolParams {
            query: "simulator".to_owned(),
            path_class: Some(SearchSymbolPathClass::Support),
            ..Default::default()
        }))
        .await
        .expect("support lookup")
        .0;
    assert_eq!(support.matches.len(), 1);
    assert_eq!(support.matches[0].stable_symbol_id, smoke.stable_symbol_id);

    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn search_symbol_scopes_rust_test_attributes_to_their_item() {
    use SearchSymbolPathClass::{Runtime, Support};

    let root = temp_workspace_root("search-symbol-rust-attributes");
    fs::create_dir_all(root.join("src")).expect("src directory");
    let source = r#"struct ConfigWindow;
impl ConfigWindow {
    #[cfg(test)]
    pub(crate) fn new(
        _size: (f32, f32),
        _position: (f32, f32),
        _thumbnail_position: (f32, f32),
    ) -> Self { Self }
    #[cfg(not(test))]
    pub(crate) fn sanitize(&mut self) {}
    #[cfg(test)] fn helper() {}
    fn resize(&mut self) {}
}
#[cfg(test)]
mod fixtures {
    use super::ConfigWindow;
    impl ConfigWindow {
        pub(crate) fn sanitize(&mut self) {}
    }
}
"#;
    fs::write(root.join("src/config_window.rs"), source).expect("Rust fixture");
    let server = server_for_workspace_root(&root).await;
    for (query, class, line) in [
        ("sanitize", Runtime, 10),
        ("sanitize", Support, 18),
        ("new", Support, 4),
        ("helper", Support, 11),
        ("resize", Runtime, 12),
    ] {
        let rows = server
            .search_symbol(Parameters(SearchSymbolParams {
                query: query.to_owned(),
                path_class: Some(class),
                path_regex: Some(r"^src/config_window\.rs$".to_owned()),
                ..Default::default()
            }))
            .await
            .expect("scoped symbol search")
            .0
            .matches;
        assert_eq!(rows.len(), 1, "{query} in {class:?}");
        assert_eq!(rows[0].line, line, "{query} in {class:?}");
        assert_eq!(rows[0].path_class.as_deref(), Some(class.as_str()));
    }
    cleanup_workspace_root(&root);
}

#[tokio::test]
async fn search_symbol_follows_only_unambiguous_rust_module_gates_across_updates() {
    use SearchSymbolPathClass::{Runtime, Support};

    let root = temp_workspace_root("search-symbol-rust-module-gates");
    let parent = r#"#[cfg(any(feature = "test-checks", test))]
pub(crate) mod test_checks;
mod production;
#[cfg(feature = "test-driver")] mod test_driver;
#[cfg(any(test, feature = "test-other"))] mod test_api;
#[cfg(test)] mod inline {}
#[cfg(test)] mod shared;
#[path = "shared.rs"] mod alias;
#[cfg(test)] mod both;
#[cfg(test)] mod nested;
"#;
    let files = [
        ("src/checks/mod.rs", parent),
        (
            "src/checks/test_checks.rs",
            "struct SampleCheck;\n\
             impl Trait for SampleCheck {}\n\
             impl Other for SampleCheck {}\n\
             #[cfg(test)] fn local_only() {}\n",
        ),
        ("src/other/test_checks.rs", "struct SampleCheck;"),
        ("src/checks/test_driver.rs", "struct RuntimeProbe;"),
        ("src/checks/test_api.rs", "struct RuntimeProbe;"),
        ("src/checks/inline.rs", "struct RuntimeProbe;"),
        ("src/checks/shared.rs", "struct RuntimeProbe;"),
        ("src/checks/both.rs", "struct RuntimeProbe;"),
        ("src/checks/both/mod.rs", "struct RuntimeProbe;"),
        ("src/checks/nested/mod.rs", "struct NestedProbe;"),
    ];
    for (path, contents) in files {
        let path = root.join(path);
        fs::create_dir_all(path.parent().expect("fixture directory")).expect("mkdir");
        fs::write(path, contents).expect("Rust fixture");
    }
    seed_manifest_snapshot(
        &root,
        "repo-001",
        "snapshot-001",
        &files.map(|(path, _)| path),
    );
    let server = server_for_workspace_root(&root).await;
    let search = async |query: &str, class: SearchSymbolPathClass| {
        let rows = server
            .search_symbol(Parameters(SearchSymbolParams {
                query: query.to_owned(),
                path_class: Some(class),
                response_mode: Some(ResponseMode::Full),
                ..Default::default()
            }))
            .await
            .expect("scoped symbol search")
            .0
            .matches;
        assert!(
            rows.iter()
                .all(|row| row.path_class.as_deref() == Some(class.as_str()))
        );
        rows
    };
    assert_eq!(search("test_checks", Support).await[0].line, 2);
    assert_eq!(search("production", Runtime).await[0].line, 3);
    let support = search("SampleCheck", Support).await;
    assert_eq!(support.len(), 3);
    assert!(
        support
            .iter()
            .all(|row| row.path == "src/checks/test_checks.rs")
    );
    let runtime = search("SampleCheck", Runtime).await;
    assert_eq!(runtime.len(), 1);
    assert_eq!(runtime[0].path, "src/other/test_checks.rs");
    assert_eq!(search("NestedProbe", Support).await.len(), 1);
    assert_eq!(search("RuntimeProbe", Runtime).await.len(), 6);

    // The child's own test stays support when only the parent's gate changes.
    let module = root.join("src/checks/mod.rs");
    rewrite_file_with_new_mtime(&module, &parent.replace(", test)", ", test, unix)"));
    assert!(search("test_checks", Support).await.is_empty());
    assert!(search("SampleCheck", Support).await.is_empty());
    assert_eq!(search("SampleCheck", Runtime).await.len(), 4);
    assert_eq!(search("local_only", Support).await.len(), 1);
    rewrite_file_with_new_mtime(&module, parent);
    assert_eq!(search("SampleCheck", Support).await.len(), 3);
    // A retained declaration must also cover newly extracted child symbols.
    rewrite_file_with_new_mtime(&root.join("src/checks/test_checks.rs"), "struct NextCheck;");
    assert_eq!(search("NextCheck", Support).await.len(), 1);
    cleanup_workspace_root(&root);
}

#[tokio::test]
async fn search_symbol_filters_by_path_class_and_path_regex() {
    let workspace_root = temp_workspace_root("search-symbol-filters");
    fs::create_dir_all(workspace_root.join("src")).expect("failed to create src fixture");
    fs::create_dir_all(workspace_root.join("tests")).expect("failed to create tests fixture");
    fs::write(
        workspace_root.join("src/lib.rs"),
        "pub fn run() {}\n\
         pub fn helper() {}\n",
    )
    .expect("failed to write runtime source");
    fs::write(workspace_root.join("tests/support.rs"), "pub fn run() {}\n")
        .expect("failed to write support source");

    let server = server_for_workspace_root(&workspace_root).await;
    let support_only = server
        .search_symbol(Parameters(SearchSymbolParams {
            query: "run".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            path_class: Some(SearchSymbolPathClass::Support),
            path_regex: None,
            limit: Some(20),
            continuation: None,
            response_mode: Some(ResponseMode::Full),
        }))
        .await
        .expect("search_symbol should respect path_class filter")
        .0;
    assert_eq!(support_only.matches.len(), 1);
    assert_eq!(support_only.matches[0].path, "tests/support.rs");

    let runtime_slice = server
        .search_symbol(Parameters(SearchSymbolParams {
            query: "run".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            path_class: None,
            path_regex: Some(r"^src/.*\.rs$".to_owned()),
            limit: Some(20),
            continuation: None,
            response_mode: Some(ResponseMode::Full),
        }))
        .await
        .expect("search_symbol should respect path_regex filter")
        .0;
    assert_eq!(runtime_slice.matches.len(), 1);
    assert_eq!(runtime_slice.matches[0].path, "src/lib.rs");

    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn core_search_symbol_rejects_abusive_path_regex_with_typed_invalid_params() {
    let server = server_for_fixture().await;
    let abusive_path_regex = "a".repeat(600);

    let error = match server
        .search_symbol(Parameters(SearchSymbolParams {
            query: "greeting".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            path_class: None,
            path_regex: Some(abusive_path_regex.clone()),
            limit: Some(20),
            continuation: None,
            response_mode: Some(ResponseMode::Full),
        }))
        .await
    {
        Ok(_) => panic!("abusive search_symbol path_regex should be rejected"),
        Err(error) => error,
    };

    assert_eq!(error.code, ErrorCode::INVALID_PARAMS);
    assert!(
        error.message.contains("invalid path_regex"),
        "path_regex validation should produce a typed invalid_params message"
    );
    assert_eq!(
        error
            .data
            .as_ref()
            .and_then(|value| value.get("path_regex"))
            .and_then(|value| value.as_str()),
        Some(abusive_path_regex.as_str())
    );
}

#[tokio::test]
async fn search_symbol_rebuilds_stale_manifest_snapshot_before_reusing_cached_corpus() {
    let workspace_root = temp_workspace_root("search-symbol-stale-manifest-snapshot");
    let src_root = workspace_root.join("src");
    fs::create_dir_all(&src_root).expect("failed to create temporary fixture");
    let source_path = src_root.join("lib.rs");
    fs::write(&source_path, "pub fn old_name() {}\n")
        .expect("failed to seed temporary fixture source");
    seed_manifest_snapshot(&workspace_root, "repo-001", "snapshot-001", &["src/lib.rs"]);

    let server = server_for_workspace_root(&workspace_root).await;
    let first = server
        .search_symbol(Parameters(SearchSymbolParams {
            query: "old_name".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            path_class: None,
            path_regex: None,
            limit: Some(20),
            continuation: None,
            response_mode: Some(ResponseMode::Full),
        }))
        .await
        .expect("search_symbol should succeed for warm snapshot")
        .0;
    assert_eq!(first.matches.len(), 1);
    assert_eq!(first.matches[0].symbol, "old_name");

    rewrite_file_with_new_mtime(&source_path, "pub fn new_name() {}\n");

    let second = server
        .search_symbol(Parameters(SearchSymbolParams {
            query: "new_name".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            path_class: None,
            path_regex: None,
            limit: Some(20),
            continuation: None,
            response_mode: Some(ResponseMode::Full),
        }))
        .await
        .expect("search_symbol should rebuild stale snapshot")
        .0;
    assert_eq!(second.matches.len(), 1);
    assert_eq!(second.matches[0].symbol, "new_name");

    let stale = server
        .search_symbol(Parameters(SearchSymbolParams {
            query: "old_name".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            path_class: None,
            path_regex: None,
            limit: Some(20),
            continuation: None,
            response_mode: Some(ResponseMode::Full),
        }))
        .await
        .expect("search_symbol should not keep stale symbol results")
        .0;
    assert!(stale.matches.is_empty());

    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn search_symbol_rebuilds_stale_manifest_backed_corpus_after_edit() {
    let workspace_root = temp_workspace_root("search-symbol-stale-manifest-edit");
    let src_root = workspace_root.join("src");
    fs::create_dir_all(&src_root).expect("failed to create temporary fixture");
    let lib_path = src_root.join("lib.rs");
    fs::write(&lib_path, "pub fn alpha() {}\n").expect("failed to seed initial source");
    seed_manifest_snapshot(&workspace_root, "repo-001", "snapshot-001", &["src/lib.rs"]);

    let server = server_for_workspace_root(&workspace_root).await;
    let first = server
        .search_symbol(Parameters(SearchSymbolParams {
            query: "alpha".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            path_class: None,
            path_regex: None,
            limit: Some(10),
            continuation: None,
            response_mode: Some(ResponseMode::Full),
        }))
        .await
        .expect("initial search_symbol call should succeed")
        .0;
    assert_eq!(first.matches.len(), 1);
    assert_eq!(first.matches[0].symbol, "alpha");

    fs::write(&lib_path, "pub fn beta_beta() {}\n").expect("failed to edit source in place");

    let second = server
        .search_symbol(Parameters(SearchSymbolParams {
            query: "beta_beta".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            path_class: None,
            path_regex: None,
            limit: Some(10),
            continuation: None,
            response_mode: Some(ResponseMode::Full),
        }))
        .await
        .expect("search_symbol should rebuild stale corpus after edit")
        .0;
    assert_eq!(second.matches.len(), 1);
    assert_eq!(second.matches[0].symbol, "beta_beta");
    assert_eq!(
        second
            .metadata
            .as_ref()
            .and_then(|metadata| metadata.get("freshness_basis"))
            .and_then(|value| value.get("cacheable"))
            .and_then(|value| value.as_bool()),
        Some(false),
        "stale manifest-backed symbol search should surface non-cacheable freshness metadata until a fresh snapshot exists"
    );
    let symbol_repository_freshness = second
        .metadata
        .as_ref()
        .and_then(|metadata| metadata.get("freshness_basis"))
        .and_then(|value| value.get("repositories"))
        .and_then(|value| value.as_array())
        .and_then(|repositories| repositories.first())
        .expect("search_symbol freshness metadata should include repository details");
    assert!(
        symbol_repository_freshness
            .get("dirty_root")
            .and_then(|value| value.as_bool())
            .is_some(),
        "search_symbol freshness metadata should include dirty_root"
    );
    assert!(
        symbol_repository_freshness
            .get("candidate_source")
            .and_then(|value| value.as_str())
            .is_some(),
        "search_symbol freshness metadata should include candidate_source"
    );
    assert!(
        symbol_repository_freshness
            .get("refresh_in_progress")
            .and_then(|value| value.as_bool())
            .is_some(),
        "search_symbol freshness metadata should include refresh_in_progress"
    );
    assert!(
        symbol_repository_freshness
            .get("active_index_tasks")
            .and_then(|value| value.as_array())
            .is_some(),
        "search_symbol freshness metadata should include active_index_tasks"
    );
    assert!(
        symbol_repository_freshness
            .get("recommended_client_behavior")
            .and_then(|value| value.as_str())
            .is_some(),
        "search_symbol freshness metadata should include recommended_client_behavior"
    );

    let stale = server
        .search_symbol(Parameters(SearchSymbolParams {
            query: "alpha".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            path_class: None,
            path_regex: None,
            limit: Some(10),
            continuation: None,
            response_mode: Some(ResponseMode::Full),
        }))
        .await
        .expect("search_symbol should not reuse stale corpus matches")
        .0;
    assert!(stale.matches.is_empty());

    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn search_text_recomputes_stale_manifest_scoped_results_after_edit() {
    let workspace_root = temp_workspace_root("search-text-stale-manifest-edit");
    let src_root = workspace_root.join("src");
    fs::create_dir_all(&src_root).expect("failed to create temporary fixture");
    let lib_path = src_root.join("lib.rs");
    fs::write(&lib_path, "pub fn alpha() {}\n").expect("failed to seed initial source");
    seed_manifest_snapshot(&workspace_root, "repo-001", "snapshot-001", &["src/lib.rs"]);

    let server = server_for_workspace_root(&workspace_root).await;
    let first = server
        .search_text(Parameters(SearchTextParams {
            query: "alpha".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            pattern_type: Some(SearchPatternType::Literal),
            path_regex: None,
            limit: Some(10),
            ..Default::default()
        }))
        .await
        .expect("initial search_text call should succeed")
        .0;
    assert_eq!(first.total_matches, 1);
    assert_eq!(first.matches[0].path, "src/lib.rs");

    rewrite_file_with_new_mtime(&lib_path, "pub fn beta_beta() {}\n");

    let second = server
        .search_text(Parameters(SearchTextParams {
            query: "beta_beta".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            pattern_type: Some(SearchPatternType::Literal),
            path_regex: None,
            limit: Some(10),
            response_mode: Some(ResponseMode::Full),
            include_context_efficiency: None,
            ..Default::default()
        }))
        .await
        .expect("search_text should recompute after edit")
        .0;
    assert_eq!(second.total_matches, 1);
    assert_eq!(second.matches[0].path, "src/lib.rs");
    assert!(second.matches[0].excerpt.contains("beta_beta"));

    let stale = server
        .search_text(Parameters(SearchTextParams {
            query: "alpha".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            pattern_type: Some(SearchPatternType::Literal),
            path_regex: None,
            limit: Some(10),
            response_mode: Some(ResponseMode::Full),
            include_context_efficiency: None,
            ..Default::default()
        }))
        .await
        .expect("search_text should not return stale matches")
        .0;
    assert_eq!(stale.total_matches, 0);
    assert!(stale.matches.is_empty());

    cleanup_workspace_root(&workspace_root);
}

/// Malformed TSX still contributes text matches even when it yields no symbols.
#[tokio::test]
async fn a_file_without_a_syntax_tree_is_found_by_its_text() {
    let workspace_root = temp_workspace_root("search-text-without-tree");
    let src_root = workspace_root.join("src");
    fs::create_dir_all(&src_root).expect("failed to create temporary fixture");
    fs::write(
        src_root.join("endless.tsx"),
        "{n(<{s()>}<T}#5:3)\ns/r:1t // needle\n",
    )
    .expect("failed to seed a file that has no syntax tree");
    fs::write(src_root.join("other.tsx"), "export function needle() {}\n")
        .expect("failed to seed an ordinary file");

    let server = server_for_workspace_root(&workspace_root).await;
    let text = server
        .search_text(Parameters(SearchTextParams {
            query: "needle".to_owned(),
            pattern_type: Some(SearchPatternType::Literal),
            limit: Some(10),
            ..Default::default()
        }))
        .await
        .expect("search_text should succeed")
        .0;
    let mut paths = text.matches.iter().map(|found| found.path.as_str());
    assert!(paths.any(|path| path == "src/endless.tsx"));
    assert_eq!(text.total_matches, 2);

    let symbols = server
        .search_symbol(Parameters(SearchSymbolParams {
            query: "needle".to_owned(),
            ..Default::default()
        }))
        .await
        .expect("search_symbol should succeed")
        .0;
    let paths = symbols.matches.iter().map(|found| found.path.as_str());
    assert_eq!(paths.collect::<Vec<_>>(), ["src/other.tsx"]);

    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn search_hybrid_recomputes_stale_manifest_scoped_results_after_edit() {
    let workspace_root = temp_workspace_root("search-hybrid-stale-manifest-edit");
    let src_root = workspace_root.join("src");
    fs::create_dir_all(&src_root).expect("failed to create temporary fixture");
    let lib_path = src_root.join("lib.rs");
    fs::write(&lib_path, "pub fn alpha() {}\n").expect("failed to seed initial source");
    seed_manifest_snapshot(&workspace_root, "repo-001", "snapshot-001", &["src/lib.rs"]);

    let server = server_for_workspace_root(&workspace_root).await;
    let first = server
        .search_hybrid(Parameters(SearchHybridParams {
            query: "alpha".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            language: Some("rust".to_owned()),
            limit: Some(10),
            weights: None,
            semantic: Some(false),
            response_mode: Some(ResponseMode::Full),
            include_context_efficiency: None,
        }))
        .await
        .expect("initial search_hybrid call should succeed")
        .0;
    assert_eq!(first.matches.len(), 1);
    assert_eq!(first.matches[0].path, "src/lib.rs");

    rewrite_file_with_new_mtime(&lib_path, "pub fn beta_beta() {}\n");

    let second = server
        .search_hybrid(Parameters(SearchHybridParams {
            query: "beta_beta".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            language: Some("rust".to_owned()),
            limit: Some(10),
            weights: None,
            semantic: Some(false),
            response_mode: Some(ResponseMode::Full),
            include_context_efficiency: None,
        }))
        .await
        .expect("search_hybrid should recompute after edit")
        .0;
    assert_eq!(second.matches.len(), 1);
    assert_eq!(second.matches[0].path, "src/lib.rs");
    assert!(second.matches[0].excerpt.contains("beta_beta"));
    assert_eq!(
        second
            .metadata
            .as_ref()
            .map(|metadata| serde_json::to_value(metadata).expect("metadata should serialize"))
            .as_ref()
            .and_then(|metadata| metadata.get("cache_debug"))
            .and_then(|value| value.get("cacheable"))
            .and_then(|value| value.as_bool()),
        Some(false),
        "full search_hybrid diagnostics should surface non-cacheable cache_debug metadata until repository data is refreshed"
    );

    let stale = server
        .search_hybrid(Parameters(SearchHybridParams {
            query: "alpha".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            language: Some("rust".to_owned()),
            limit: Some(10),
            weights: None,
            semantic: Some(false),
            response_mode: Some(ResponseMode::Full),
            include_context_efficiency: None,
        }))
        .await
        .expect("search_hybrid should not return stale matches")
        .0;
    assert!(stale.matches.is_empty());

    cleanup_workspace_root(&workspace_root);
}
