//! Tree-sitter anchor selection and deterministic replay of `search_structural` matches.

use super::*;
use frigg::mcp::types::{StructuralAnchorSelection, StructuralResultMode};

#[tokio::test]
async fn rattle_outlines_and_queries_distinguish_contracts_from_calls() {
    use serde_json::{from_value, json};

    let root = temp_workspace_root("rattle-contracts");
    let path = "src/ledger.rt";
    fs::create_dir_all(root.join("src")).expect("create source directory");
    fs::write(
        root.join(path),
        "pub struct Book { pub pages: u32, ghost proof: { True } }\n\
        impl Book {\n\
            pub fn post(&self)\n\
            requires { check() }\n\
            { prove! { check() }; check(); }\n\
        }\n\
        fn check() {}\n",
    )
    .expect("Rattle module");
    fs::write(root.join("src/ledger_test.rt"), "fn check() {}").expect("test module");
    fs::write(root.join("src/ledger.rs"), "fn check() {}").expect("unrelated Rust");
    let server = server_for_workspace_root(&root).await;
    let files = server
        .list_files(Parameters(ListFilesParams {
            language: Some("rt".into()),
            path_class: Some(SearchSymbolPathClass::Support),
            ..Default::default()
        }))
        .await
        .expect("Rattle test filter")
        .0
        .files;
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].path, "src/ledger_test.rt");
    let outline = server
        .document_symbols(Parameters(DocumentSymbolsParams {
            path: path.into(),
            top_level_only: Some(false),
            response_mode: Some(ResponseMode::Full),
            ..Default::default()
        }))
        .await
        .expect("Rattle outline")
        .0
        .symbols;
    let children = |name| {
        &outline
            .iter()
            .find(|item| item.symbol == name)
            .expect("container")
            .children
    };
    assert_eq!(children("Book").len(), 1);
    assert_eq!(children("Book")[0].symbol, "pages");
    assert_eq!(children("impl Book")[0].symbol, "post");
    let methods = server
        .search_symbol(Parameters(SearchSymbolParams {
            query: "crate::ledger::Book::post".into(),
            response_mode: Some(ResponseMode::Full),
            ..Default::default()
        }))
        .await
        .expect("qualified method")
        .0
        .matches;
    assert_eq!(methods.len(), 1);
    assert_eq!(methods[0].signature.as_deref(), Some("ledger::Book::post"));
    let tree = server
        .inspect_syntax_tree(Parameters(
            from_value(json!({
                "path": path, "line": 4, "column": 13
            }))
            .expect("inspect parameters"),
        ))
        .await
        .expect("inspect proof")
        .0;
    assert_eq!(tree.language, "rattle");
    assert!(
        tree.ancestors
            .iter()
            .any(|node| node.kind == "contract_clause")
    );
    for (language, query, line) in [
        ("rt", "(contract_clause body: (proof_block) @condition)", 4),
        ("rattle", "(call_expression) @call", 5),
    ] {
        let result = server
            .search_structural(Parameters(
                from_value(json!({
                    "language": language, "query": query
                }))
                .expect("query parameters"),
            ))
            .await
            .expect("Rattle syntax query")
            .0;
        assert_eq!(result.matches.len(), 1);
        assert_eq!(result.matches[0].path, path);
        assert_eq!(result.matches[0].line, line);
        assert_eq!(result.metadata.expect("metadata")["language"], "rattle");
    }
    cleanup_workspace_root(&root);
}

#[tokio::test]
async fn search_structural_returns_deterministic_rust_matches() {
    let server = server_for_fixture().await;
    let repository_id = public_repository_id(&server).await;
    let first = server
        .search_structural(Parameters(SearchStructuralParams {
            query: "(function_item) @fn".to_owned(),
            language: Some("rust".to_owned()),
            repository_id: Some("repo-001".to_owned()),
            path_regex: Some(r"src/lib\.rs$".to_owned()),
            limit: Some(20),
            result_mode: None,
            primary_capture: None,
            include_follow_up_structural: None,
            continuation: None,
        }))
        .await
        .expect("search_structural should return matches")
        .0;
    let second = server
        .search_structural(Parameters(SearchStructuralParams {
            query: "(function_item) @fn".to_owned(),
            language: Some("rust".to_owned()),
            repository_id: Some("repo-001".to_owned()),
            path_regex: Some(r"src/lib\.rs$".to_owned()),
            limit: Some(20),
            result_mode: None,
            primary_capture: None,
            include_follow_up_structural: None,
            continuation: None,
        }))
        .await
        .expect("search_structural should be deterministic")
        .0;

    assert_eq!(
        first
            .matches
            .iter()
            .map(|matched| {
                (
                    matched.repository_id.clone(),
                    matched.path.clone(),
                    matched.line,
                    matched.column,
                    matched.end_line,
                    matched.end_column,
                    matched.excerpt.clone(),
                )
            })
            .collect::<Vec<_>>(),
        second
            .matches
            .iter()
            .map(|matched| {
                (
                    matched.repository_id.clone(),
                    matched.path.clone(),
                    matched.line,
                    matched.column,
                    matched.end_line,
                    matched.end_column,
                    matched.excerpt.clone(),
                )
            })
            .collect::<Vec<_>>()
    );
    assert!(!first.matches.is_empty());
    assert_eq!(first.matches[0].repository_id, repository_id);
    assert_eq!(first.matches[0].path, "src/lib.rs");
    assert!(first.matches[0].line >= 1);

    let note = first
        .note
        .as_ref()
        .expect("search_structural should emit metadata note");
    let note_json: serde_json::Value =
        serde_json::from_str(note).expect("search_structural note should be valid JSON");
    assert_eq!(
        first
            .metadata
            .as_ref()
            .expect("search_structural should emit typed metadata"),
        &note_json
    );
    assert_eq!(note_json["source"], "tree_sitter_query");
    assert_eq!(note_json["heuristic"], false);
    assert!(note_json.get("skipped_file").is_none());
}

#[tokio::test]
async fn structural_search_identifies_a_skipped_file_without_losing_valid_matches() {
    let root = temp_workspace_root("structural-skipped-file");
    fs::create_dir_all(&root).expect("create workspace");
    fs::write(root.join("example.rs"), "fn example() {}\n").expect("write Rust source");
    fs::write(root.join("snapshot.rs"), b"// \xff\n").expect("write non-UTF-8 snapshot");
    let server = server_for_workspace_root(&root).await;
    let params = serde_json::from_value(serde_json::json!({
        "query": "(function_item) @fn", "language": "rust"
    }))
    .expect("structural search parameters");
    let answer = server
        .search_structural(Parameters(params))
        .await
        .expect("search readable files")
        .0;
    assert!(!answer.completeness.complete);
    assert_eq!(answer.matches[0].path, "example.rs");
    assert_eq!(
        answer.metadata.expect("coverage diagnostics")["skipped_file"]["path"],
        "snapshot.rs"
    );
    cleanup_workspace_root(&root);
}

#[tokio::test]
async fn search_structural_returns_deterministic_blade_matches() {
    let workspace_root = temp_workspace_root("search-structural-blade");
    let blade_root = workspace_root.join("resources/views/components/dashboard");
    fs::create_dir_all(&blade_root).expect("failed to create temporary blade fixture");
    fs::write(
        blade_root.join("panel.blade.php"),
        "<x-slot:icon />\n\
         <x-alert.banner />\n\
         <livewire:orders.table />\n\
         <flux:button wire:click=\"save\" wire:model.live=\"state\" />\n",
    )
    .expect("failed to seed temporary blade fixture");
    let server = server_for_workspace_root(&workspace_root).await;

    let first = server
        .search_structural(Parameters(SearchStructuralParams {
            query: "(self_closing_tag (tag_name) @tag)".to_owned(),
            language: Some("blade".to_owned()),
            repository_id: Some("repo-001".to_owned()),
            path_regex: Some(r"panel\.blade\.php$".to_owned()),
            limit: Some(20),
            result_mode: None,
            primary_capture: None,
            include_follow_up_structural: None,
            continuation: None,
        }))
        .await
        .expect("search_structural should return blade matches")
        .0;
    let second = server
        .search_structural(Parameters(SearchStructuralParams {
            query: "(self_closing_tag (tag_name) @tag)".to_owned(),
            language: Some("blade".to_owned()),
            repository_id: Some("repo-001".to_owned()),
            path_regex: Some(r"panel\.blade\.php$".to_owned()),
            limit: Some(20),
            result_mode: None,
            primary_capture: None,
            include_follow_up_structural: None,
            continuation: None,
        }))
        .await
        .expect("search_structural should deterministically return blade matches")
        .0;

    assert_eq!(first.matches.len(), second.matches.len());
    assert!(!first.matches.is_empty());
    assert!(
        first
            .matches
            .iter()
            .any(|matched| matched.excerpt == "x-slot:icon"),
        "expected blade structural match for x-slot tag"
    );
    let blade_metadata = first
        .metadata
        .as_ref()
        .expect("search_structural should emit typed metadata")
        .get("blade")
        .expect("blade aggregate metadata should be present");
    assert_eq!(
        blade_metadata["livewire_components"],
        serde_json::json!(["orders.table"])
    );
    assert_eq!(
        blade_metadata["wire_directives"],
        serde_json::json!(["wire:click", "wire:model.live"])
    );
    assert_eq!(
        blade_metadata["flux_components"],
        serde_json::json!(["flux:button"])
    );
    assert_eq!(blade_metadata["flux_registry_version"], "2026-03-08-mvp");
    assert_eq!(blade_metadata["relations_detected"], 1);

    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn search_structural_returns_typescript_tsx_matches() {
    let workspace_root = temp_workspace_root("search-structural-typescript");
    let src_root = workspace_root.join("src");
    fs::create_dir_all(&src_root).expect("failed to create temporary tsx fixture");
    fs::write(
        src_root.join("App.tsx"),
        "export function App() {\n\
             return <Card />;\n\
         }\n",
    )
    .expect("failed to seed temporary tsx fixture");
    let server = server_for_workspace_root(&workspace_root).await;

    let response = server
        .search_structural(Parameters(SearchStructuralParams {
            query: "(jsx_self_closing_element) @jsx".to_owned(),
            language: Some("tsx".to_owned()),
            repository_id: Some("repo-001".to_owned()),
            path_regex: Some(r"App\.tsx$".to_owned()),
            limit: Some(20),
            result_mode: None,
            primary_capture: None,
            include_follow_up_structural: None,
            continuation: None,
        }))
        .await
        .expect("search_structural should return typescript matches")
        .0;

    assert_eq!(response.matches.len(), 1);
    assert_eq!(response.matches[0].path, "src/App.tsx");
    assert_eq!(response.matches[0].excerpt, "<Card />");
    assert_eq!(
        response
            .metadata
            .as_ref()
            .expect("search_structural should emit typed metadata")["language"],
        "typescript"
    );

    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn search_structural_returns_python_matches() {
    let workspace_root = temp_workspace_root("search-structural-python");
    let src_root = workspace_root.join("src");
    fs::create_dir_all(&src_root).expect("failed to create temporary python fixture");
    fs::write(
        src_root.join("app.py"),
        concat!(
            "def first():\n",
            "    return 1\n",
            "\n",
            "def second():\n",
            "    return 2\n",
        ),
    )
    .expect("failed to seed temporary python fixture");
    let server = server_for_workspace_root(&workspace_root).await;

    let response = server
        .search_structural(Parameters(SearchStructuralParams {
            query: "(function_definition) @fn".to_owned(),
            language: Some("py".to_owned()),
            repository_id: Some("repo-001".to_owned()),
            path_regex: Some(r"app\.py$".to_owned()),
            limit: Some(20),
            result_mode: None,
            primary_capture: None,
            include_follow_up_structural: None,
            continuation: None,
        }))
        .await
        .expect("search_structural should return python matches")
        .0;

    assert_eq!(response.matches.len(), 2);
    assert_eq!(response.matches[0].path, "src/app.py");
    assert_eq!(
        response
            .metadata
            .as_ref()
            .expect("search_structural should emit typed metadata")["language"],
        "python"
    );

    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn search_structural_returns_additional_baseline_language_matches() {
    let workspace_root = temp_workspace_root("search-structural-additional-baselines");
    let src_root = workspace_root.join("src");
    fs::create_dir_all(&src_root).expect("failed to create temporary baseline fixtures");
    fs::write(
        src_root.join("main.go"),
        concat!("package main\n", "func helper() string { return \"ok\" }\n",),
    )
    .expect("failed to seed temporary go fixture");
    fs::write(
        src_root.join("App.kt"),
        concat!(
            "class Service {\n",
            "    fun run(): String = \"ok\"\n",
            "}\n",
            "fun helper(): String = \"ok\"\n",
        ),
    )
    .expect("failed to seed temporary kotlin fixture");
    fs::write(
        src_root.join("Main.java"),
        concat!(
            "class JavaService {\n",
            "    String run() { return \"ok\"; }\n",
            "}\n",
            "interface Runner {\n",
            "    String find();\n",
            "}\n",
        ),
    )
    .expect("failed to seed temporary java fixture");
    fs::write(
        src_root.join("init.lua"),
        concat!("function Service.run()\n", "    return \"ok\"\n", "end\n",),
    )
    .expect("failed to seed temporary lua fixture");
    fs::write(
        src_root.join("main.roc"),
        concat!("greet = |name| name\n", "id = 1\n",),
    )
    .expect("failed to seed temporary roc fixture");
    fs::write(
        src_root.join("main.nim"),
        concat!("proc helper(): string =\n", "  \"ok\"\n",),
    )
    .expect("failed to seed temporary nim fixture");
    let server = server_for_workspace_root(&workspace_root).await;

    let go_response = server
        .search_structural(Parameters(SearchStructuralParams {
            query: "(function_declaration) @fn".to_owned(),
            language: Some("golang".to_owned()),
            repository_id: Some("repo-001".to_owned()),
            path_regex: Some(r"main\.go$".to_owned()),
            limit: Some(20),
            result_mode: None,
            primary_capture: None,
            include_follow_up_structural: None,
            continuation: None,
        }))
        .await
        .expect("search_structural should return go matches")
        .0;
    assert_eq!(go_response.matches.len(), 1);
    assert_eq!(
        go_response.metadata.as_ref().expect("typed metadata")["language"],
        "go"
    );

    let kotlin_response = server
        .search_structural(Parameters(SearchStructuralParams {
            query: "(function_declaration) @fn".to_owned(),
            language: Some("kt".to_owned()),
            repository_id: Some("repo-001".to_owned()),
            path_regex: Some(r"App\.kt$".to_owned()),
            limit: Some(20),
            result_mode: None,
            primary_capture: None,
            include_follow_up_structural: None,
            continuation: None,
        }))
        .await
        .expect("search_structural should return kotlin matches")
        .0;
    assert_eq!(kotlin_response.matches.len(), 2);
    assert_eq!(
        kotlin_response.metadata.as_ref().expect("typed metadata")["language"],
        "kotlin"
    );

    let java_response = server
        .search_structural(Parameters(SearchStructuralParams {
            query: "(method_declaration) @fn".to_owned(),
            language: Some("java".to_owned()),
            repository_id: Some("repo-001".to_owned()),
            path_regex: Some(r"Main\.java$".to_owned()),
            limit: Some(20),
            result_mode: None,
            primary_capture: None,
            include_follow_up_structural: None,
            continuation: None,
        }))
        .await
        .expect("search_structural should return java matches")
        .0;
    assert_eq!(java_response.matches.len(), 2);
    assert_eq!(
        java_response.metadata.as_ref().expect("typed metadata")["language"],
        "java"
    );

    let lua_response = server
        .search_structural(Parameters(SearchStructuralParams {
            query: "(function_declaration) @fn".to_owned(),
            language: Some("lua".to_owned()),
            repository_id: Some("repo-001".to_owned()),
            path_regex: Some(r"init\.lua$".to_owned()),
            limit: Some(20),
            result_mode: None,
            primary_capture: None,
            include_follow_up_structural: None,
            continuation: None,
        }))
        .await
        .expect("search_structural should return lua matches")
        .0;
    assert_eq!(lua_response.matches.len(), 1);
    assert_eq!(
        lua_response.metadata.as_ref().expect("typed metadata")["language"],
        "lua"
    );

    let roc_response = server
        .search_structural(Parameters(SearchStructuralParams {
            query: "(value_declaration) @value".to_owned(),
            language: Some("roc".to_owned()),
            repository_id: Some("repo-001".to_owned()),
            path_regex: Some(r"main\.roc$".to_owned()),
            limit: Some(20),
            result_mode: None,
            primary_capture: None,
            include_follow_up_structural: None,
            continuation: None,
        }))
        .await
        .expect("search_structural should return roc matches")
        .0;
    assert_eq!(roc_response.matches.len(), 2);
    assert_eq!(
        roc_response.metadata.as_ref().expect("typed metadata")["language"],
        "roc"
    );

    let nim_response = server
        .search_structural(Parameters(SearchStructuralParams {
            query: "(proc_declaration) @proc".to_owned(),
            language: Some("nims".to_owned()),
            repository_id: Some("repo-001".to_owned()),
            path_regex: Some(r"main\.nim$".to_owned()),
            limit: Some(20),
            result_mode: None,
            primary_capture: None,
            include_follow_up_structural: None,
            continuation: None,
        }))
        .await
        .expect("search_structural should return nim matches")
        .0;
    assert_eq!(nim_response.matches.len(), 1);
    assert_eq!(
        nim_response.metadata.as_ref().expect("typed metadata")["language"],
        "nim"
    );

    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn search_structural_rejects_unsupported_language_with_typed_error() {
    let server = server_for_fixture().await;
    let error = match server
        .search_structural(Parameters(SearchStructuralParams {
            query: "(function_item) @fn".to_owned(),
            language: Some("javascript".to_owned()),
            repository_id: Some("repo-001".to_owned()),
            path_regex: None,
            limit: Some(20),
            result_mode: None,
            primary_capture: None,
            include_follow_up_structural: None,
            continuation: None,
        }))
        .await
    {
        Ok(_) => panic!("unsupported structural search language should fail"),
        Err(error) => error,
    };

    assert_eq!(error.code, ErrorCode::INVALID_PARAMS);
    assert_eq!(error_code_tag(&error), Some("invalid_params"));
    assert_eq!(retryable_tag(&error), Some(false));
    assert_eq!(
        error_data_field(&error, "supported_languages"),
        &serde_json::json!([
            "rust",
            "php",
            "blade",
            "typescript",
            "python",
            "go",
            "kotlin",
            "java",
            "lua",
            "roc",
            "nim",
            "blood",
            "goose",
            "rattle"
        ])
    );
}

#[tokio::test]
async fn search_structural_rejects_invalid_query_with_typed_error() {
    let server = server_for_fixture().await;
    let error = match server
        .search_structural(Parameters(SearchStructuralParams {
            query: "(function_item @broken".to_owned(),
            language: Some("rust".to_owned()),
            repository_id: Some("repo-001".to_owned()),
            path_regex: None,
            limit: Some(20),
            result_mode: None,
            primary_capture: None,
            include_follow_up_structural: None,
            continuation: None,
        }))
        .await
    {
        Ok(_) => panic!("invalid structural query should fail"),
        Err(error) => error,
    };

    assert_eq!(error.code, ErrorCode::INVALID_PARAMS);
    assert_eq!(error_code_tag(&error), Some("invalid_params"));
    assert_eq!(retryable_tag(&error), Some(false));
    assert!(
        error.message.contains("invalid structural query"),
        "unexpected error message: {}",
        error.message
    );
}

#[tokio::test]
async fn search_structural_rejects_zero_limit_before_issuing_a_continuation() {
    let server = server_for_fixture().await;
    let error = match server
        .search_structural(Parameters(SearchStructuralParams {
            query: "(function_item) @fn".to_owned(),
            language: Some("rust".to_owned()),
            repository_id: Some("repo-001".to_owned()),
            path_regex: Some(r"src/lib\\.rs$".to_owned()),
            limit: Some(0),
            result_mode: Some(StructuralResultMode::Matches),
            primary_capture: None,
            include_follow_up_structural: None,
            continuation: None,
        }))
        .await
    {
        Ok(_) => panic!("zero-limit structural search must fail before allocating a continuation"),
        Err(error) => error,
    };

    assert_eq!(error.code, ErrorCode::INVALID_PARAMS);
    assert_eq!(error_code_tag(&error), Some("invalid_params"));
    assert_eq!(
        error.message,
        "limit must be greater than zero when provided"
    );
}

#[tokio::test]
async fn search_structural_opt_in_returns_per_match_follow_up_structural() {
    let server = server_for_fixture().await;
    let response = server
        .search_structural(Parameters(SearchStructuralParams {
            query: "(function_item) @fn".to_owned(),
            language: Some("rust".to_owned()),
            repository_id: Some("repo-001".to_owned()),
            path_regex: Some(r"src/lib\.rs$".to_owned()),
            limit: Some(20),
            result_mode: None,
            primary_capture: None,
            include_follow_up_structural: Some(true),
            continuation: None,
        }))
        .await
        .expect("search_structural should return matches with follow-up suggestions")
        .0;

    let first_match = response
        .matches
        .first()
        .expect("search_structural should return at least one match");
    assert_eq!(first_match.path, "src/lib.rs");
    assert_eq!(first_match.follow_up_structural.len(), 2);
    assert_eq!(
        first_match.follow_up_structural[0].params.query,
        "(function_item) @match"
    );
    assert_eq!(
        first_match.follow_up_structural[0]
            .params
            .path_regex
            .as_deref(),
        Some("^src/lib\\.rs$")
    );
    assert_eq!(first_match.follow_up_structural[1].params.path_regex, None);
}

#[tokio::test]
async fn search_structural_defaults_to_grouped_match_rows_for_multi_capture_query() {
    let server = server_for_fixture().await;
    let response = server
        .search_structural(Parameters(SearchStructuralParams {
            query: "(function_item name: (identifier) @name) @match".to_owned(),
            language: Some("rust".to_owned()),
            repository_id: Some("repo-001".to_owned()),
            path_regex: Some(r"src/lib\.rs$".to_owned()),
            limit: Some(20),
            result_mode: None,
            primary_capture: None,
            include_follow_up_structural: None,
            continuation: None,
        }))
        .await
        .expect("grouped structural search should succeed")
        .0;

    assert_eq!(response.result_mode, StructuralResultMode::Matches);
    assert_eq!(response.matches.len(), 1);
    assert_eq!(
        response.matches[0].anchor_capture_name.as_deref(),
        Some("match")
    );
    assert_eq!(
        response.matches[0].anchor_selection,
        StructuralAnchorSelection::MatchCapture
    );
    assert_eq!(response.matches[0].captures.len(), 2);
    assert_eq!(response.matches[0].captures[0].name, "match");
    assert_eq!(response.matches[0].captures[1].name, "name");
    assert!(
        response
            .metadata
            .as_ref()
            .and_then(|value| value.get("noisy_result_hints"))
            .and_then(|value| value.as_array())
            .is_some_and(|items| !items.is_empty())
    );
}

#[tokio::test]
async fn search_structural_capture_mode_remains_available_for_debugging() {
    let server = server_for_fixture().await;
    let response = server
        .search_structural(Parameters(SearchStructuralParams {
            query: "(function_item name: (identifier) @name) @match".to_owned(),
            language: Some("rust".to_owned()),
            repository_id: Some("repo-001".to_owned()),
            path_regex: Some(r"src/lib\.rs$".to_owned()),
            limit: Some(20),
            result_mode: Some(StructuralResultMode::Captures),
            primary_capture: Some("name".to_owned()),
            include_follow_up_structural: None,
            continuation: None,
        }))
        .await
        .expect("capture mode structural search should succeed")
        .0;

    assert_eq!(response.result_mode, StructuralResultMode::Captures);
    assert_eq!(response.matches.len(), 2);
    assert!(response.matches.iter().all(|matched| {
        matched.anchor_selection == StructuralAnchorSelection::CaptureRow
            && matched.captures.len() == 1
    }));
}

#[tokio::test]
async fn search_structural_v2_continuation_walks_all_files_in_path_order() {
    let workspace_root = temp_workspace_root("search-structural-v2-continuation");
    let src_root = workspace_root.join("src");
    fs::create_dir_all(src_root.join("a")).expect("failed to create structural fixture");
    for (path, source) in [
        ("b.rs", "fn fifth() {}\nfn sixth() {}\n"),
        ("a/z.rs", "fn second() {}\nfn third() {}\nfn fourth() {}\n"),
        ("a.rs", "\nfn first() {}\n"),
    ] {
        fs::write(src_root.join(path), source).expect("failed to seed structural fixture");
    }
    // Files are searched in parallel, so later ones can fill a page before an earlier one is read.
    let more_files = (0..60).map(|number| format!("src/c{number:02}.rs"));
    let more_files = more_files.collect::<Vec<_>>();
    for path in &more_files {
        fs::write(workspace_root.join(path), "fn more() {}\n")
            .expect("failed to seed structural fixture");
    }
    let server = server_for_workspace_root(&workspace_root).await;
    let mut continuation = None;
    let mut pages = Vec::new();
    loop {
        let page = server
            .search_structural(Parameters(SearchStructuralParams {
                query: "(function_item name: (identifier) @name)".to_owned(),
                language: Some("rust".to_owned()),
                repository_id: Some("repo-001".to_owned()),
                path_regex: Some(r"^src/".to_owned()),
                limit: Some(2),
                result_mode: Some(StructuralResultMode::Matches),
                primary_capture: None,
                include_follow_up_structural: None,
                continuation,
            }))
            .await
            .expect("structural page should succeed")
            .0;
        assert_eq!(page.completeness.total, Some(66));
        pages.push(
            page.matches
                .iter()
                .map(|matched| (matched.path.clone(), matched.line, matched.excerpt.clone()))
                .collect::<Vec<_>>(),
        );
        continuation = page.completeness.continuation;
        assert_eq!(page.completeness.truncated, continuation.is_some());
        if continuation.is_none() {
            break;
        }
    }
    let row = |path: &str, line, name: &str| (path.to_owned(), line, name.to_owned());
    let more_pages = more_files
        .chunks(2)
        .map(|files| [row(&files[0], 1, "more"), row(&files[1], 1, "more")]);
    assert_eq!(pages.split_off(3), more_pages.collect::<Vec<_>>());
    assert_eq!(
        pages,
        [
            [row("src/a.rs", 2, "first"), row("src/a/z.rs", 1, "second")],
            [
                row("src/a/z.rs", 2, "third"),
                row("src/a/z.rs", 3, "fourth")
            ],
            [row("src/b.rs", 1, "fifth"), row("src/b.rs", 2, "sixth")],
        ]
    );

    cleanup_workspace_root(&workspace_root);
}
