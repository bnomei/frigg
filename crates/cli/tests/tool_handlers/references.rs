//! `find_references` counts matches before pagination. Partial SCIP coverage can
//! supply precise hits, but a miss still requires a heuristic search.

use super::*;
use frigg::mcp::types::NavigationTargetSelectionStatus;

#[tokio::test]
async fn find_references_total_matches_preserves_pre_page_active_mode_cardinality() {
    let workspace_root = temp_workspace_root("find-references-limit-page");
    let src_root = workspace_root.join("src");
    fs::create_dir_all(&src_root).expect("failed to create temporary fixture");
    fs::write(
        src_root.join("lib.rs"),
        "pub struct User;\n\
         pub fn a() { let _ = User; }\n\
         pub fn b() { let _ = User; }\n\
         pub fn c() { let _ = User; }\n\
         pub fn d() { let _ = User; }\n\
         pub fn e() { let _ = User; }\n\
         pub fn f() { let _ = User; }\n",
    )
    .expect("failed to seed temporary fixture source");
    let server = server_for_workspace_root(&workspace_root).await;

    let zero_limit = match server
        .find_references(Parameters(FindReferencesParams {
            symbol: Some("User".to_owned()),
            target: None,
            repository_id: Some("repo-001".to_owned()),
            path: None,
            line: None,
            column: None,
            include_definition: Some(false),
            include_follow_up_structural: None,
            limit: Some(0),
            continuation: None,
            response_mode: Some(ResponseMode::Full),
        }))
        .await
    {
        Ok(_) => {
            panic!("zero-width navigation pages must not issue a non-progressing continuation")
        }
        Err(error) => error,
    };
    assert_eq!(zero_limit.code, ErrorCode::INVALID_PARAMS);

    let unlimited = server
        .find_references(Parameters(FindReferencesParams {
            target: None,
            symbol: Some("User".to_owned()),
            repository_id: Some("repo-001".to_owned()),
            path: None,
            line: None,
            column: None,
            include_definition: Some(false),
            include_follow_up_structural: None,
            limit: Some(50),
            continuation: None,
            response_mode: Some(ResponseMode::Full),
        }))
        .await
        .expect("find_references should return heuristic references")
        .0;
    assert!(
        unlimited.matches.len() > 2,
        "fixture must expose more than the truncated page size, got {}",
        unlimited.matches.len()
    );

    let limited = server
        .find_references(Parameters(FindReferencesParams {
            target: None,
            symbol: Some("User".to_owned()),
            repository_id: Some("repo-001".to_owned()),
            path: None,
            line: None,
            column: None,
            include_definition: Some(false),
            include_follow_up_structural: None,
            limit: Some(2),
            continuation: None,
            response_mode: Some(ResponseMode::Full),
        }))
        .await
        .expect("find_references should return heuristic references")
        .0;

    assert_eq!(limited.matches.len(), 2, "limit must truncate the page");
    assert_eq!(
        limited.total_matches, unlimited.total_matches,
        "total_matches must retain the active-mode count before the page limit"
    );
    assert!(limited.total_matches > limited.matches.len());
    assert_eq!(limited.completeness.total, Some(limited.total_matches));
    assert!(limited.completeness.truncated);
    assert!(!limited.completeness.complete);
    let continuation = limited
        .completeness
        .continuation
        .clone()
        .expect("a bounded navigation page must issue a v2 continuation");

    let resumed = server
        .find_references(Parameters(FindReferencesParams {
            target: None,
            symbol: Some("User".to_owned()),
            repository_id: Some("repo-001".to_owned()),
            path: None,
            line: None,
            column: None,
            include_definition: Some(false),
            include_follow_up_structural: None,
            limit: Some(2),
            continuation: Some(continuation),
            response_mode: Some(ResponseMode::Full),
        }))
        .await
        .expect("matching v2 continuation should recompute the next page")
        .0;
    assert!(!resumed.matches.is_empty());
    assert_ne!(resumed.matches[0].line, limited.matches[0].line);
    assert_eq!(resumed.completeness.total, Some(unlimited.total_matches));
}

#[tokio::test]
async fn core_find_references_returns_heuristic_metadata_and_matches() {
    let workspace_root = temp_workspace_root("find-references");
    let src_root = workspace_root.join("src");
    fs::create_dir_all(&src_root).expect("failed to create temporary fixture");
    fs::write(
        src_root.join("lib.rs"),
        "pub struct User;\n\
         pub fn create_user() -> User { User }\n\
         pub fn use_user() { let _ = User; }\n",
    )
    .expect("failed to seed temporary fixture source");
    let server = server_for_workspace_root(&workspace_root).await;
    let repository_id = public_repository_id(&server).await;

    let response = server
        .find_references(Parameters(FindReferencesParams {
            target: None,
            symbol: Some("User".to_owned()),
            repository_id: Some("repo-001".to_owned()),
            path: None,
            line: None,
            column: None,
            include_definition: Some(false),
            include_follow_up_structural: None,
            limit: Some(20),
            continuation: None,
            response_mode: Some(ResponseMode::Full),
        }))
        .await
        .expect("find_references should return heuristic references")
        .0;

    assert!(
        response.matches.len() >= 2,
        "expected at least two deterministic heuristic references"
    );
    assert_eq!(response.total_matches, response.matches.len());
    assert_eq!(response.mode, NavigationMode::HeuristicNoPrecise);
    assert_eq!(response.matches[0].repository_id, repository_id);
    assert_eq!(response.matches[0].symbol, "User");
    assert_eq!(response.matches[0].path, "src/lib.rs");
    assert_eq!(response.matches[0].line, 2);
    assert_eq!(response.matches[0].column, 25);
    assert_eq!(
        response.matches[0].match_kind,
        ReferenceMatchKind::Reference
    );

    let note = response
        .note
        .as_ref()
        .expect("find_references should emit heuristic metadata");
    let note_json: serde_json::Value =
        serde_json::from_str(note).expect("find_references note should be valid JSON");
    assert_eq!(
        response
            .metadata
            .as_ref()
            .expect("find_references should emit typed metadata"),
        &note_json
    );
    assert_eq!(note_json["heuristic"], true);
    assert_eq!(note_json["confidence"]["low"], response.matches.len());
    assert_eq!(note_json["resolution_source"], "symbol");
    let freshness = note_json
        .get("freshness_basis")
        .expect("find_references metadata should include freshness_basis");
    assert!(
        freshness
            .get("cacheable")
            .and_then(|value| value.as_bool())
            .is_some(),
        "find_references freshness_basis should include cacheable"
    );
    let repository = freshness
        .get("repositories")
        .and_then(|value| value.as_array())
        .and_then(|repositories| repositories.first())
        .expect("find_references freshness_basis should include repository details");
    assert!(
        repository
            .get("dirty_root")
            .and_then(|value| value.as_bool())
            .is_some(),
        "find_references freshness repository should include dirty_root"
    );
    assert!(
        repository
            .get("refresh_in_progress")
            .and_then(|value| value.as_bool())
            .is_some(),
        "find_references freshness repository should include refresh_in_progress"
    );
    assert!(
        repository
            .get("active_index_tasks")
            .and_then(|value| value.as_array())
            .is_some(),
        "find_references freshness repository should include active_index_tasks"
    );
    assert!(
        repository
            .get("recommended_client_behavior")
            .and_then(|value| value.as_str())
            .is_some(),
        "find_references freshness repository should include recommended_client_behavior"
    );
    assert_eq!(note_json["target_selection"]["ambiguous_query"], false);
    assert_eq!(note_json["target_selection"]["candidate_count"], 1);
    assert!(
        note_json["resource_budgets"]["source"]["max_file_bytes"]
            .as_u64()
            .is_some()
    );
    assert!(
        note_json["resource_usage"]["source"]["files_discovered"]
            .as_u64()
            .unwrap_or(0)
            >= 1
    );

    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn find_references_includes_definition_when_requested_by_default() {
    let workspace_root = temp_workspace_root("find-references-include-definition");
    let src_root = workspace_root.join("src");
    fs::create_dir_all(&src_root).expect("failed to create temporary fixture");
    fs::write(
        src_root.join("lib.rs"),
        "pub struct User;\n\
         pub fn create_user() -> User { User }\n\
         pub fn use_user() { let _ = User; }\n",
    )
    .expect("failed to seed temporary fixture source");
    let server = server_for_workspace_root(&workspace_root).await;

    let response = server
        .find_references(Parameters(FindReferencesParams {
            target: None,
            symbol: Some("User".to_owned()),
            repository_id: Some("repo-001".to_owned()),
            path: None,
            line: None,
            column: None,
            include_definition: None,
            include_follow_up_structural: None,
            limit: Some(20),
            continuation: None,
            response_mode: Some(ResponseMode::Full),
        }))
        .await
        .expect("find_references should return heuristic references with a definition row")
        .0;

    assert_eq!(response.mode, NavigationMode::HeuristicNoPrecise);
    assert_eq!(
        response
            .matches
            .first()
            .expect("definition row should be present")
            .match_kind,
        ReferenceMatchKind::Definition
    );
    assert!(
        response
            .matches
            .iter()
            .any(|entry| entry.match_kind == ReferenceMatchKind::Reference)
    );

    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn find_references_opt_in_returns_follow_up_structural() {
    let workspace_root = temp_workspace_root("find-references-follow-up-structural");
    let src_root = workspace_root.join("src");
    fs::create_dir_all(&src_root).expect("failed to create temporary fixture");
    fs::write(
        src_root.join("lib.rs"),
        "pub fn greeting() -> &'static str { \"hello\" }\n\
         pub fn caller() { let _ = greeting(); }\n",
    )
    .expect("failed to seed temporary fixture source");
    let server = server_for_workspace_root(&workspace_root).await;
    let repository_id = public_repository_id(&server).await;

    let response = server
        .find_references(Parameters(FindReferencesParams {
            symbol: Some("greeting".to_owned()),
            target: None,
            repository_id: Some("repo-001".to_owned()),
            path: None,
            line: None,
            column: None,
            include_definition: Some(false),
            include_follow_up_structural: Some(true),
            limit: Some(20),
            continuation: None,
            response_mode: Some(ResponseMode::Full),
        }))
        .await
        .expect("find_references should return follow-up structural suggestions when opted in")
        .0;

    let reference_match = response
        .matches
        .first()
        .expect("fixture should return a reference match");
    assert!(!reference_match.follow_up_structural.is_empty());
    assert_eq!(
        reference_match.follow_up_structural[0].params.repository_id,
        repository_id
    );
    assert_eq!(
        reference_match.follow_up_structural[0]
            .params
            .path_regex
            .as_deref(),
        Some("^src/lib\\.rs$")
    );

    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn precision_precedence_find_references_prefers_precise_matches() {
    let workspace_root = temp_workspace_root("precision-precedence-precise");
    let src_root = workspace_root.join("src");
    fs::create_dir_all(&src_root).expect("failed to create temporary fixture");
    fs::write(
        src_root.join("lib.rs"),
        "pub struct User;\n\
         pub fn heuristic_marker() { let _ = User; }\n\
         pub fn precise_marker() {}\n",
    )
    .expect("failed to seed temporary fixture source");
    write_scip_fixture(
        &workspace_root,
        "references.json",
        r#"{
          "documents": [
            {
              "relative_path": "src/lib.rs",
              "occurrences": [
                { "symbol": "scip-rust pkg repo#User", "range": [0, 11, 15], "symbol_roles": 1 },
                { "symbol": "scip-rust pkg repo#User", "range": [2, 31, 35], "symbol_roles": 8 }
              ],
              "symbols": [
                {
                  "symbol": "scip-rust pkg repo#User",
                  "display_name": "User",
                  "kind": "struct",
                  "relationships": []
                }
              ]
            }
          ]
        }"#,
    );
    let server = server_for_workspace_root(&workspace_root).await;
    let repository_id = public_repository_id(&server).await;

    let response = server
        .find_references(Parameters(FindReferencesParams {
            target: None,
            symbol: Some("User".to_owned()),
            repository_id: Some("repo-001".to_owned()),
            path: None,
            line: None,
            column: None,
            include_definition: Some(false),
            include_follow_up_structural: None,
            limit: Some(20),
            continuation: None,
            response_mode: Some(ResponseMode::Full),
        }))
        .await
        .expect("find_references should resolve precise references first")
        .0;

    assert_eq!(response.matches.len(), 1);
    assert_eq!(response.mode, NavigationMode::Precise);
    assert_eq!(response.matches[0].repository_id, repository_id);
    assert_eq!(response.matches[0].symbol, "User");
    assert_eq!(response.matches[0].path, "src/lib.rs");
    assert_eq!(response.matches[0].line, 3);
    assert_eq!(response.matches[0].column, 32);
    assert_eq!(
        response.matches[0].match_kind,
        ReferenceMatchKind::Reference
    );

    let note = response
        .note
        .as_ref()
        .expect("find_references should emit precision metadata");
    let note_json: serde_json::Value =
        serde_json::from_str(note).expect("find_references note should be valid JSON");
    assert_eq!(note_json["precision"], "precise");
    assert_eq!(note_json["heuristic"], false);
    assert_eq!(note_json["precise"]["reference_count"], 1);
    assert_eq!(note_json["precise"]["artifacts_ingested"], 1);
    assert!(
        note_json["precise"]["candidate_directories"]
            .as_array()
            .is_some_and(|directories| !directories.is_empty())
    );
    assert!(
        note_json["precise"]["discovered_artifacts"]
            .as_array()
            .is_some_and(|artifacts| !artifacts.is_empty())
    );
    assert!(
        note_json["resource_usage"]["scip"]["artifacts_discovered_bytes"]
            .as_u64()
            .unwrap_or(0)
            > 0
    );

    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn precision_precedence_find_references_prefers_protobuf_scip_matches() {
    let workspace_root = temp_workspace_root("precision-precedence-precise-protobuf");
    let src_root = workspace_root.join("src");
    fs::create_dir_all(&src_root).expect("failed to create temporary fixture");
    fs::write(
        src_root.join("lib.rs"),
        "pub struct User;\n\
         pub fn heuristic_marker() { let _ = User; }\n\
         pub fn precise_marker() {}\n",
    )
    .expect("failed to seed temporary fixture source");
    write_scip_protobuf_fixture(&workspace_root, "references.scip");
    let server = server_for_workspace_root(&workspace_root).await;
    let repository_id = public_repository_id(&server).await;

    let response = server
        .find_references(Parameters(FindReferencesParams {
            target: None,
            symbol: Some("User".to_owned()),
            repository_id: Some("repo-001".to_owned()),
            path: None,
            line: None,
            column: None,
            include_definition: Some(false),
            include_follow_up_structural: None,
            limit: Some(20),
            continuation: None,
            response_mode: Some(ResponseMode::Full),
        }))
        .await
        .expect("find_references should resolve precise references from protobuf scip")
        .0;

    assert_eq!(response.matches.len(), 1);
    assert_eq!(response.mode, NavigationMode::Precise);
    assert_eq!(response.matches[0].repository_id, repository_id);
    assert_eq!(response.matches[0].symbol, "User");
    assert_eq!(response.matches[0].path, "src/lib.rs");
    assert_eq!(response.matches[0].line, 3);
    assert_eq!(response.matches[0].column, 32);
    assert_eq!(
        response.matches[0].match_kind,
        ReferenceMatchKind::Reference
    );

    let note = response
        .note
        .as_ref()
        .expect("find_references should emit precision metadata");
    let note_json: serde_json::Value =
        serde_json::from_str(note).expect("find_references note should be valid JSON");
    assert_eq!(note_json["precision"], "precise");
    assert_eq!(note_json["heuristic"], false);
    assert_eq!(note_json["precise"]["reference_count"], 1);
    assert_eq!(note_json["precise"]["artifacts_ingested"], 1);
    assert!(
        note_json["precise"]["discovered_artifacts"][0]
            .as_str()
            .is_some_and(|path| path.ends_with(".frigg/scip/references.scip"))
    );

    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn find_references_falls_back_to_direct_precise_symbol_when_corpus_symbol_is_missing() {
    let workspace_root = temp_workspace_root("find-references-direct-precise-fallback");
    let views_root = workspace_root.join("resources/views");
    let lang_root = workspace_root.join("lang");
    fs::create_dir_all(&views_root).expect("failed to create blade fixture root");
    fs::create_dir_all(&lang_root).expect("failed to create lang fixture root");
    fs::write(
        views_root.join("welcome.blade.php"),
        "{{ __('Settings') }}\n",
    )
    .expect("failed to seed blade fixture");
    fs::write(
        lang_root.join("en.json"),
        "{\n  \"Settings\": \"Settings\"\n}\n",
    )
    .expect("failed to seed lang fixture");
    write_scip_fixture(
        &workspace_root,
        "translations.json",
        r#"{
          "documents": [
            {
              "relative_path": "lang/en.json",
              "occurrences": [
                { "symbol": "trans/`json:Settings`.", "range": [1, 3, 11], "symbol_roles": 1 }
              ],
              "symbols": [
                {
                  "symbol": "trans/`json:Settings`.",
                  "display_name": "Settings",
                  "kind": "string",
                  "relationships": []
                }
              ]
            },
            {
              "relative_path": "resources/views/welcome.blade.php",
              "occurrences": [
                { "symbol": "trans/`json:Settings`.", "range": [0, 6, 16], "symbol_roles": 8 }
              ],
              "symbols": []
            }
          ]
        }"#,
    );
    let server = server_for_workspace_root(&workspace_root).await;
    let repository_id = public_repository_id(&server).await;

    let response = server
        .find_references(Parameters(FindReferencesParams {
            symbol: Some("Settings".to_owned()),
            target: None,
            repository_id: Some("repo-001".to_owned()),
            path: None,
            line: None,
            column: None,
            include_definition: Some(false),
            include_follow_up_structural: None,
            limit: Some(20),
            continuation: None,
            response_mode: Some(ResponseMode::Full),
        }))
        .await
        .expect("find_references should fall back to direct precise symbols")
        .0;

    assert_eq!(response.mode, NavigationMode::Precise);
    assert_eq!(response.matches.len(), 1);
    assert_eq!(response.matches[0].repository_id, repository_id);
    assert_eq!(response.matches[0].symbol, "Settings");
    assert_eq!(
        response.matches[0].path,
        "resources/views/welcome.blade.php"
    );
    assert_eq!(response.matches[0].line, 1);
    assert_eq!(response.matches[0].column, 7);
    assert_eq!(
        response.matches[0].match_kind,
        ReferenceMatchKind::Reference
    );

    let note = response
        .note
        .as_ref()
        .expect("find_references should emit precision metadata");
    let note_json: serde_json::Value =
        serde_json::from_str(note).expect("find_references note should be valid JSON");
    assert_eq!(note_json["precision"], "precise");
    assert_eq!(note_json["heuristic"], false);
    assert_eq!(note_json["resolution_source"], "symbol_precise_direct");
    assert_eq!(note_json["target_precise_symbol"], "trans/`json:Settings`.");
    assert_eq!(note_json["precise"]["reference_count"], 1);

    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn find_references_falls_back_to_direct_precise_config_symbol_when_corpus_symbol_is_missing()
{
    let workspace_root = temp_workspace_root("find-references-direct-precise-config");
    let config_root = workspace_root.join("config");
    let controller_root = workspace_root.join("app/Http/Controllers");
    fs::create_dir_all(&config_root).expect("failed to create config fixture root");
    fs::create_dir_all(&controller_root).expect("failed to create controller fixture root");
    let config_source =
        "return [\n    'registration_enabled' => env('REGISTRATION_ENABLED', true),\n];\n";
    let controller_source = "if (config('features.registration_enabled')) { return true; }\n";
    fs::write(config_root.join("features.php"), config_source)
        .expect("failed to seed config fixture");
    fs::write(
        controller_root.join("RegisterController.php"),
        controller_source,
    )
    .expect("failed to seed controller fixture");
    let config_definition_column = config_source
        .find("registration_enabled")
        .expect("config key should exist in definition");
    let controller_reference_column = controller_source
        .find("features.registration_enabled")
        .expect("config lookup should exist in reference");
    write_scip_fixture(
        &workspace_root,
        "config_references.json",
        &format!(
            r#"{{
          "documents": [
            {{
              "relative_path": "config/features.php",
              "occurrences": [
                {{ "symbol": "config/`key:features.registration_enabled`.", "range": [1, {config_definition_column}, {config_definition_column_end}], "symbol_roles": 1 }}
              ],
              "symbols": [
                {{
                  "symbol": "config/`key:features.registration_enabled`.",
                  "display_name": "features.registration_enabled",
                  "kind": "property",
                  "relationships": []
                }}
              ]
            }},
            {{
              "relative_path": "app/Http/Controllers/RegisterController.php",
              "occurrences": [
                {{ "symbol": "config/`key:features.registration_enabled`.", "range": [0, {controller_reference_column}, {controller_reference_column_end}], "symbol_roles": 8 }}
              ],
              "symbols": []
            }}
          ]
        }}"#,
            config_definition_column = config_definition_column,
            config_definition_column_end = config_definition_column + "registration_enabled".len(),
            controller_reference_column = controller_reference_column,
            controller_reference_column_end =
                controller_reference_column + "features.registration_enabled".len(),
        ),
    );
    let server = server_for_workspace_root(&workspace_root).await;
    let repository_id = public_repository_id(&server).await;

    let response = server
        .find_references(Parameters(FindReferencesParams {
            symbol: Some("features.registration_enabled".to_owned()),
            target: None,
            repository_id: Some("repo-001".to_owned()),
            path: None,
            line: None,
            column: None,
            include_definition: Some(false),
            include_follow_up_structural: None,
            limit: Some(20),
            continuation: None,
            response_mode: Some(ResponseMode::Full),
        }))
        .await
        .expect("find_references should fall back to direct precise config symbols")
        .0;

    assert_eq!(response.mode, NavigationMode::Precise);
    assert_eq!(response.matches.len(), 1);
    assert_eq!(response.matches[0].repository_id, repository_id);
    assert_eq!(response.matches[0].symbol, "features.registration_enabled");
    assert_eq!(
        response.matches[0].path,
        "app/Http/Controllers/RegisterController.php"
    );
    assert_eq!(response.matches[0].line, 1);
    assert_eq!(response.matches[0].column, controller_reference_column + 1);
    assert_eq!(
        response.matches[0].match_kind,
        ReferenceMatchKind::Reference
    );

    let note = response
        .note
        .as_ref()
        .expect("find_references should emit precision metadata");
    let note_json: serde_json::Value =
        serde_json::from_str(note).expect("find_references note should be valid JSON");
    assert_eq!(note_json["precision"], "precise");
    assert_eq!(note_json["heuristic"], false);
    assert_eq!(note_json["resolution_source"], "symbol_precise_direct");
    assert_eq!(
        note_json["target_precise_symbol"],
        "config/`key:features.registration_enabled`."
    );
    assert_eq!(note_json["precise"]["reference_count"], 1);

    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn find_references_lists_php_and_blade_relations_with_and_without_scip_data() {
    let workspace_root = temp_workspace_root("find-references-relations");
    // Relation rows point to the source declaration, not the line containing the name.
    // Two methods in one file distinguish method-level attribution from file-level attribution.
    let sender = "<?php\nnamespace App;\nclass Sender {\n    public function send() {\n        new Mail();\n    }\n    public function pack() {\n        new Envelope();\n    }\n}\n";
    let cases: [(_, _, _, _, _, &[usize]); 5] = [
        (
            "Contract",
            "app/Contract.php",
            "<?php\nnamespace App;\ninterface Contract {}\n",
            "app/Report.php",
            "<?php\nnamespace App;\nclass Report\n    implements Contract {}\n",
            &[3, 4],
        ),
        (
            "Mail",
            "app/Mail.php",
            "<?php\nnamespace App;\nclass Mail {}\n",
            "app/Sender.php",
            sender,
            &[4, 5],
        ),
        (
            "Envelope",
            "app/Envelope.php",
            "<?php\nnamespace App;\nclass Envelope {}\n",
            "app/Sender.php",
            sender,
            &[7, 8],
        ),
        (
            "layout",
            "resources/views/layout.blade.php",
            "<main></main>\n",
            "resources/views/page.blade.php",
            "<p></p>\n@include('layout')\n",
            &[1, 2],
        ),
        // PHP class resolution ignores case, but a literal match does not.
        (
            "Base",
            "app/Base.php",
            "<?php\nnamespace App;\nclass Base {}\n",
            "app/Child.php",
            "<?php\nnamespace App;\nclass Child\n    extends base {}\n",
            &[3],
        ),
    ];
    for (_, target, target_source, user, user_source, _) in cases {
        for (path, source) in [(target, target_source), (user, user_source)] {
            let path = workspace_root.join(path);
            fs::create_dir_all(path.parent().expect("fixture should have a parent"))
                .expect("failed to create temporary fixture");
            fs::write(path, source).expect("failed to seed temporary fixture");
        }
    }
    // A case variant in another namespace must not make `App\Contract` ambiguous.
    fs::write(
        workspace_root.join("app/OtherContract.php"),
        "<?php\nnamespace Other;\ninterface CONTRACT {}\n",
    )
    .expect("failed to seed temporary fixture");

    for with_scip_data in [false, true] {
        if with_scip_data {
            write_scip_protobuf_fixture(&workspace_root, "unrelated.scip");
        }
        let server = server_for_workspace_root(&workspace_root).await;
        for (symbol, _, _, user, _, lines) in cases {
            let response = server
                .find_references(Parameters(FindReferencesParams {
                    target: None,
                    symbol: Some(symbol.to_owned()),
                    repository_id: Some("repo-001".to_owned()),
                    path: None,
                    line: None,
                    column: None,
                    include_definition: Some(false),
                    include_follow_up_structural: None,
                    limit: Some(20),
                    continuation: None,
                    response_mode: Some(ResponseMode::Full),
                }))
                .await
                .expect("find_references should return heuristic references")
                .0;
            let rows = response
                .matches
                .iter()
                .map(|found| (found.path.as_str(), found.line))
                .collect::<Vec<_>>();
            assert_eq!(
                rows,
                lines.iter().map(|line| (user, *line)).collect::<Vec<_>>(),
                "{symbol}, with SCIP data: {with_scip_data}"
            );
        }
    }

    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn find_references_supplements_precise_php_method_results_with_blade_hits() {
    let workspace_root = temp_workspace_root("find-references-php-method-supplement");
    let models_root = workspace_root.join("app/Models");
    let policies_root = workspace_root.join("app/Policies/CourseDocuments");
    let tests_root = workspace_root.join("tests/Feature/Models");
    let views_root = workspace_root.join("resources/views/components/courses");
    fs::create_dir_all(&models_root).expect("failed to create models fixture root");
    fs::create_dir_all(&policies_root).expect("failed to create policies fixture root");
    fs::create_dir_all(&tests_root).expect("failed to create tests fixture root");
    fs::create_dir_all(&views_root).expect("failed to create views fixture root");
    let course_source = "<?php\n\
namespace App\\Models;\n\
\n\
class Course\n\
{\n\
    public function submissionsOpen(): bool\n\
    {\n\
        return true;\n\
    }\n\
\n\
    public function phpReference(): bool\n\
    {\n\
        return $this->submissionsOpen();\n\
    }\n\
}\n";
    let blade_source = "@if ($course->submissionsOpen()) open @endif\n";
    let policy_source = "<?php\n\
namespace App\\Policies\\CourseDocuments;\n\
\n\
class CanReplaceCourseSubmission\n\
{\n\
    public function allowed(object $course): bool\n\
    {\n\
        return $course->submissionsOpen();\n\
    }\n\
}\n";
    let test_source = "<?php\n\
it('keeps course submissions open state deterministic', function (): void {\n\
    expect($course->submissionsOpen())->toBeTrue();\n\
});\n";
    fs::write(models_root.join("Course.php"), course_source).expect("failed to seed model fixture");
    fs::write(views_root.join("⚡documents-panel.blade.php"), blade_source)
        .expect("failed to seed blade fixture");
    fs::write(
        policies_root.join("CanReplaceCourseSubmission.php"),
        policy_source,
    )
    .expect("failed to seed policy fixture");
    fs::write(tests_root.join("CourseTest.php"), test_source).expect("failed to seed test fixture");
    let definition_line = 6usize;
    let definition_column = course_source
        .lines()
        .nth(definition_line - 1)
        .and_then(|line| line.find("submissionsOpen"))
        .expect("method definition should exist");
    let php_reference_line = 13usize;
    let php_reference_column = course_source
        .lines()
        .nth(php_reference_line - 1)
        .and_then(|line| line.find("submissionsOpen"))
        .expect("php method reference should exist");
    write_scip_fixture(
        &workspace_root,
        "php_method_references.json",
        &format!(
            r#"{{
          "documents": [
            {{
              "relative_path": "app/Models/Course.php",
              "occurrences": [
                {{ "symbol": "scip-php composer app#App\\Models\\Course::submissionsOpen", "range": [{definition_line_zero}, {definition_column}, {definition_column_end}], "symbol_roles": 1 }},
                {{ "symbol": "scip-php composer app#App\\Models\\Course::submissionsOpen", "range": [{php_reference_line_zero}, {php_reference_column}, {php_reference_column_end}], "symbol_roles": 8 }}
              ],
              "symbols": [
                {{
                  "symbol": "scip-php composer app#App\\Models\\Course::submissionsOpen",
                  "display_name": "submissionsOpen",
                  "kind": "method",
                  "relationships": []
                }}
              ]
            }}
          ]
        }}"#,
            definition_line_zero = definition_line - 1,
            definition_column = definition_column,
            definition_column_end = definition_column + "submissionsOpen".len(),
            php_reference_line_zero = php_reference_line - 1,
            php_reference_column = php_reference_column,
            php_reference_column_end = php_reference_column + "submissionsOpen".len(),
        ),
    );
    let server = server_for_workspace_root(&workspace_root).await;

    let response = server
        .find_references(Parameters(FindReferencesParams {
            symbol: Some("submissionsOpen".to_owned()),
            target: None,
            repository_id: Some("repo-001".to_owned()),
            path: None,
            line: None,
            column: None,
            include_definition: Some(false),
            include_follow_up_structural: None,
            limit: Some(20),
            continuation: None,
            response_mode: Some(ResponseMode::Full),
        }))
        .await
        .expect("find_references should supplement precise PHP method references")
        .0;

    assert_eq!(response.mode, NavigationMode::PrecisePartial);
    assert_eq!(response.total_matches, 4);
    assert_eq!(response.matches.len(), 4);
    assert_eq!(response.matches[0].path, "app/Models/Course.php");
    assert_eq!(response.matches[0].line, php_reference_line);
    assert_eq!(response.matches[0].precision.as_deref(), Some("precise"));
    assert_eq!(response.matches[0].fallback_reason, None);
    let supplemental_paths = response
        .matches
        .iter()
        .skip(1)
        .map(|matched| {
            assert_eq!(matched.precision.as_deref(), Some("heuristic"));
            assert_eq!(
                matched.fallback_reason.as_deref(),
                Some("precise_supplemented")
            );
            matched.path.clone()
        })
        .collect::<Vec<_>>();
    assert!(
        supplemental_paths
            .contains(&"app/Policies/CourseDocuments/CanReplaceCourseSubmission.php".to_owned())
    );
    assert!(
        supplemental_paths
            .contains(&"resources/views/components/courses/⚡documents-panel.blade.php".to_owned())
    );
    assert!(supplemental_paths.contains(&"tests/Feature/Models/CourseTest.php".to_owned()));

    let note = response
        .note
        .as_ref()
        .expect("find_references should emit mixed precision metadata");
    let note_json: serde_json::Value =
        serde_json::from_str(note).expect("find_references note should be valid JSON");
    assert_eq!(note_json["precision"], "precise_partial");
    assert_eq!(note_json["heuristic"], false);
    assert_eq!(note_json["precise"]["reference_count"], 1);
    assert_eq!(note_json["heuristic_supplement"]["eligible"], true);
    assert_eq!(note_json["heuristic_supplement"]["applied"], true);
    assert_eq!(note_json["heuristic_supplement"]["match_count"], 3);

    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn precision_precedence_find_references_falls_back_to_heuristic_when_precise_absent() {
    let workspace_root = temp_workspace_root("precision-precedence-heuristic");
    let src_root = workspace_root.join("src");
    fs::create_dir_all(&src_root).expect("failed to create temporary fixture");
    fs::write(
        src_root.join("lib.rs"),
        "pub struct User;\n\
         pub fn create_user() -> User { User }\n\
         pub fn use_user() { let _ = User; }\n",
    )
    .expect("failed to seed temporary fixture source");
    let server = server_for_workspace_root(&workspace_root).await;

    let response = server
        .find_references(Parameters(FindReferencesParams {
            target: None,
            symbol: Some("User".to_owned()),
            repository_id: Some("repo-001".to_owned()),
            path: None,
            line: None,
            column: None,
            include_definition: Some(false),
            include_follow_up_structural: None,
            limit: Some(20),
            continuation: None,
            response_mode: Some(ResponseMode::Full),
        }))
        .await
        .expect("find_references should fall back to heuristic references")
        .0;

    assert!(
        response.matches.len() >= 2,
        "expected deterministic heuristic fallback references"
    );
    assert_eq!(response.mode, NavigationMode::HeuristicNoPrecise);

    let note = response
        .note
        .as_ref()
        .expect("find_references should emit precision fallback metadata");
    let note_json: serde_json::Value =
        serde_json::from_str(note).expect("find_references note should be valid JSON");
    assert_eq!(note_json["precision"], "heuristic");
    assert_eq!(note_json["heuristic"], true);
    assert_eq!(note_json["fallback_reason"], "precise_absent");
    assert_eq!(
        note_json["precise_absence_reason"],
        "no_scip_artifacts_discovered"
    );
    assert_eq!(note_json["precise"]["artifacts_discovered"], 0);
    assert_eq!(note_json["precise"]["artifacts_failed"], 0);
    assert_eq!(note_json["precise"]["reference_count"], 0);
    assert!(
        note_json["precise"]["candidate_directories"]
            .as_array()
            .is_some_and(|directories| directories.iter().any(|path| {
                path.as_str()
                    .is_some_and(|path| path.ends_with(".frigg/scip"))
            }))
    );
    assert_eq!(
        note_json["precise"]["discovered_artifacts"]
            .as_array()
            .map(|artifacts| artifacts.len()),
        Some(0)
    );

    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn find_references_reports_failed_scip_artifact_details_in_note_metadata() {
    let workspace_root = temp_workspace_root("find-references-failed-artifact-details");
    let src_root = workspace_root.join("src");
    fs::create_dir_all(&src_root).expect("failed to create temporary fixture");
    fs::write(
        src_root.join("lib.rs"),
        "pub struct User;\n\
         pub fn create_user() -> User { User }\n\
         pub fn use_user() { let _ = User; }\n",
    )
    .expect("failed to seed temporary fixture source");
    write_scip_fixture(&workspace_root, "broken.json", "{ invalid json");
    let server = server_for_workspace_root(&workspace_root).await;

    let response = server
        .find_references(Parameters(FindReferencesParams {
            target: None,
            symbol: Some("User".to_owned()),
            repository_id: Some("repo-001".to_owned()),
            path: None,
            line: None,
            column: None,
            include_definition: Some(false),
            include_follow_up_structural: None,
            limit: Some(20),
            continuation: None,
            response_mode: Some(ResponseMode::Full),
        }))
        .await
        .expect("find_references should fall back to heuristic references")
        .0;

    let note = response
        .note
        .as_ref()
        .expect("find_references should emit precision fallback metadata");
    let note_json: serde_json::Value =
        serde_json::from_str(note).expect("find_references note should be valid JSON");

    assert_eq!(note_json["precision"], "heuristic");
    assert_eq!(note_json["fallback_reason"], "precise_absent");
    assert_eq!(
        note_json["precise_absence_reason"],
        "scip_artifact_ingest_failed"
    );
    assert_eq!(note_json["precise"]["artifacts_failed"], 1);
    assert_eq!(
        note_json["precise"]["failed_artifacts"][0]["stage"],
        "ingest_payload"
    );
    assert!(
        note_json["precise"]["failed_artifacts"][0]["artifact_label"]
            .as_str()
            .unwrap_or_default()
            .ends_with(".frigg/scip/broken.json")
    );
    assert!(
        !note_json["precise"]["failed_artifacts"][0]["detail"]
            .as_str()
            .unwrap_or_default()
            .is_empty(),
        "expected parse failure detail in failed artifact metadata"
    );

    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn find_references_reports_target_selection_metadata_for_ambiguous_symbol_queries() {
    let workspace_root = temp_workspace_root("find-references-ambiguous-symbol");
    let src_root = workspace_root.join("src");
    fs::create_dir_all(&src_root).expect("failed to create temporary fixture");
    fs::write(src_root.join("a.rs"), "pub fn invalid_params() {}\n")
        .expect("failed to seed first source file");
    fs::write(src_root.join("b.rs"), "pub fn invalid_params() {}\n")
        .expect("failed to seed second source file");
    let server = server_for_workspace_root(&workspace_root).await;

    let response = server
        .find_references(Parameters(FindReferencesParams {
            symbol: Some("invalid_params".to_owned()),
            target: None,
            repository_id: Some("repo-001".to_owned()),
            path: None,
            line: None,
            column: None,
            include_definition: Some(false),
            include_follow_up_structural: None,
            limit: Some(20),
            continuation: None,
            response_mode: Some(ResponseMode::Full),
        }))
        .await
        .expect("find_references should require disambiguation for ambiguous symbol names")
        .0;

    assert_eq!(response.total_matches, 0);
    assert!(response.matches.is_empty());
    assert_eq!(response.mode, NavigationMode::UnavailableNoPrecise);
    let selection = response
        .target_selection
        .as_ref()
        .expect("find_references should surface target selection details");
    assert_eq!(
        selection.status,
        NavigationTargetSelectionStatus::DisambiguationRequired
    );
    assert_eq!(selection.symbol_query, "invalid_params");
    assert_eq!(selection.candidate_count, 2);
    assert_eq!(selection.same_rank_candidate_count, 2);
    assert_eq!(selection.candidates.len(), 2);
    assert_eq!(selection.candidates[0].path, "src/a.rs");
    assert_eq!(selection.candidates[1].path, "src/b.rs");

    let note = response
        .note
        .as_ref()
        .expect("find_references should emit selection metadata in note");
    let note_json: serde_json::Value =
        serde_json::from_str(note).expect("find_references note should be valid JSON");
    assert_eq!(note_json["resolution_source"], "symbol");
    assert_eq!(note_json["disambiguation_required"], true);
    assert_eq!(
        note_json["target_selection"]["status"],
        "disambiguation_required"
    );
    assert_eq!(note_json["target_selection"]["candidate_count"], 2);
    assert_eq!(
        note_json["target_selection"]["same_rank_candidate_count"],
        2
    );

    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn find_references_precise_results_round_trip_through_stable_symbol_id() {
    let workspace_root = temp_workspace_root("find-references-precise-target-pinning");
    let src_root = workspace_root.join("src");
    let benches_root = workspace_root.join("benches");
    fs::create_dir_all(&src_root).expect("failed to create runtime fixture");
    fs::create_dir_all(&benches_root).expect("failed to create bench fixture");
    fs::write(
        src_root.join("lib.rs"),
        "pub fn try_execute() {}\n\
         pub fn runtime_caller() { try_execute(); }\n",
    )
    .expect("failed to seed runtime source file");
    fs::write(
        benches_root.join("runtime_bottlenecks.rs"),
        "pub fn try_execute() {}\n\
         pub fn bench_caller() { try_execute(); }\n",
    )
    .expect("failed to seed bench source file");
    write_scip_fixture(
        &workspace_root,
        "target-pinning.json",
        r#"{
          "documents": [
            {
              "relative_path": "src/lib.rs",
              "occurrences": [
                { "symbol": "scip-rust pkg repo#z_runtime_try_execute", "range": [0, 7, 18], "symbol_roles": 1 },
                { "symbol": "scip-rust pkg repo#runtime_caller", "range": [1, 7, 21], "symbol_roles": 1 },
                { "symbol": "scip-rust pkg repo#z_runtime_try_execute", "range": [1, 26, 37], "symbol_roles": 8 }
              ],
              "symbols": [
                {
                  "symbol": "scip-rust pkg repo#z_runtime_try_execute",
                  "display_name": "try_execute",
                  "kind": "function",
                  "relationships": []
                },
                {
                  "symbol": "scip-rust pkg repo#runtime_caller",
                  "display_name": "runtime_caller",
                  "kind": "function",
                  "relationships": [
                    { "symbol": "scip-rust pkg repo#z_runtime_try_execute", "is_reference": true }
                  ]
                }
              ]
            },
            {
              "relative_path": "benches/runtime_bottlenecks.rs",
              "occurrences": [
                { "symbol": "scip-rust pkg repo#a_bench_try_execute", "range": [0, 7, 18], "symbol_roles": 1 },
                { "symbol": "scip-rust pkg repo#bench_caller", "range": [1, 7, 19], "symbol_roles": 1 },
                { "symbol": "scip-rust pkg repo#a_bench_try_execute", "range": [1, 24, 35], "symbol_roles": 8 }
              ],
              "symbols": [
                {
                  "symbol": "scip-rust pkg repo#a_bench_try_execute",
                  "display_name": "try_execute",
                  "kind": "function",
                  "relationships": []
                },
                {
                  "symbol": "scip-rust pkg repo#bench_caller",
                  "display_name": "bench_caller",
                  "kind": "function",
                  "relationships": [
                    { "symbol": "scip-rust pkg repo#a_bench_try_execute", "is_reference": true }
                  ]
                }
              ]
            }
          ]
        }"#,
    );

    let server = server_for_workspace_root(&workspace_root).await;
    let search = server
        .search_symbol(Parameters(SearchSymbolParams {
            query: "try_execute".to_owned(),
            repository_id: Some("repo-001".to_owned()),
            path_class: None,
            path_regex: None,
            limit: Some(20),
            continuation: None,
            response_mode: Some(ResponseMode::Full),
        }))
        .await
        .expect("search_symbol should surface ambiguous exact-name candidates")
        .0;
    let runtime_symbol_id = search
        .matches
        .iter()
        .find(|matched| matched.path == "src/lib.rs")
        .and_then(|matched| matched.stable_symbol_id.clone())
        .expect("runtime search result should expose a stable symbol id");

    let response = server
        .find_references(Parameters(FindReferencesParams {
            symbol: Some(runtime_symbol_id.clone()),
            target: None,
            repository_id: Some("repo-001".to_owned()),
            path: None,
            line: None,
            column: None,
            include_definition: Some(false),
            include_follow_up_structural: None,
            limit: Some(20),
            continuation: None,
            response_mode: Some(ResponseMode::Full),
        }))
        .await
        .expect("find_references should resolve a stable symbol id without name ambiguity")
        .0;

    assert_eq!(response.matches.len(), 1);
    assert_eq!(response.matches[0].symbol, "try_execute");
    assert_eq!(response.matches[0].path, "src/lib.rs");
    assert_eq!(response.matches[0].line, 2);
    assert_eq!(
        response.matches[0].stable_symbol_id.as_deref(),
        Some(runtime_symbol_id.as_str())
    );
    let selection = response
        .target_selection
        .as_ref()
        .expect("find_references should keep resolved target selection details");
    assert_eq!(selection.status, NavigationTargetSelectionStatus::Resolved);
    assert_eq!(
        selection.selected_stable_symbol_id.as_deref(),
        Some(runtime_symbol_id.as_str())
    );

    let note = response
        .note
        .as_ref()
        .expect("find_references should emit target selection metadata");
    let note_json: serde_json::Value =
        serde_json::from_str(note).expect("find_references note should be valid JSON");
    assert_eq!(note_json["resolution_source"], "symbol");
    assert_eq!(note_json["target_selection"]["selected_path"], "src/lib.rs");
    assert_eq!(
        note_json["target_selection"]["selected_path_class"],
        "runtime"
    );
    assert_eq!(note_json["precise"]["reference_count"], 1);

    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn find_references_matches_precise_typescript_symbols_without_display_names() {
    let workspace_root = temp_workspace_root("find-references-typescript-symbol-tail");
    let src_root = workspace_root.join("src");
    fs::create_dir_all(&src_root).expect("failed to create temporary typescript fixture");
    fs::write(
        src_root.join("auth.ts"),
        "const requireServerUser = () => {};\n\
         export function handler() {\n\
             requireServerUser();\n\
         }\n",
    )
    .expect("failed to seed temporary typescript fixture");
    write_scip_fixture(
        &workspace_root,
        "typescript-tail.json",
        r#"{
          "documents": [
            {
              "relative_path": "src/auth.ts",
              "occurrences": [
                {
                  "symbol": "scip-typescript npm app 1.0.0 src/auth.ts:requireServerUser.",
                  "range": [0, 6, 23],
                  "symbol_roles": 1
                },
                {
                  "symbol": "scip-typescript npm app 1.0.0 src/auth.ts:handler.",
                  "range": [1, 16, 23],
                  "symbol_roles": 1
                },
                {
                  "symbol": "scip-typescript npm app 1.0.0 src/auth.ts:requireServerUser.",
                  "range": [2, 4, 21],
                  "symbol_roles": 8
                }
              ],
              "symbols": [
                {
                  "symbol": "scip-typescript npm app 1.0.0 src/auth.ts:requireServerUser.",
                  "display_name": "",
                  "kind": "function",
                  "relationships": []
                },
                {
                  "symbol": "scip-typescript npm app 1.0.0 src/auth.ts:handler.",
                  "display_name": "handler",
                  "kind": "function",
                  "relationships": []
                }
              ]
            }
          ]
        }"#,
    );

    let server = server_for_workspace_root(&workspace_root).await;
    let response = server
        .find_references(Parameters(FindReferencesParams {
            symbol: Some("requireServerUser".to_owned()),
            target: None,
            repository_id: Some("repo-001".to_owned()),
            path: None,
            line: None,
            column: None,
            include_definition: Some(false),
            include_follow_up_structural: None,
            limit: Some(20),
            continuation: None,
            response_mode: Some(ResponseMode::Full),
        }))
        .await
        .expect("find_references should resolve precise TypeScript references")
        .0;

    assert_eq!(response.mode, NavigationMode::Precise);
    assert_eq!(response.matches.len(), 1);
    assert_eq!(response.matches[0].symbol, "requireServerUser");
    assert_eq!(response.matches[0].path, "src/auth.ts");
    assert_eq!(response.matches[0].line, 3);
    assert_eq!(response.matches[0].column, 5);

    let note = response
        .note
        .as_ref()
        .expect("find_references should emit precise metadata");
    let note_json: serde_json::Value =
        serde_json::from_str(note).expect("find_references note should be valid JSON");
    assert_eq!(note_json["precision"], "precise");
    assert_eq!(
        note_json["target_precise_symbol"],
        "scip-typescript npm app 1.0.0 src/auth.ts:requireServerUser."
    );

    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn find_references_retains_precise_matches_when_other_scip_artifact_exceeds_budget() {
    let workspace_root = temp_workspace_root("find-references-scip-budget");
    let src_root = workspace_root.join("src");
    fs::create_dir_all(&src_root).expect("failed to create temporary fixture");
    fs::write(
        src_root.join("lib.rs"),
        "pub struct User;\n\
         pub fn create_user() -> User { User }\n",
    )
    .expect("failed to seed source fixture");
    write_scip_fixture(
        &workspace_root,
        "references.json",
        r#"{
          "documents": [
            {
              "relative_path": "src/lib.rs",
              "occurrences": [
                { "symbol": "scip-rust pkg repo#User", "range": [0, 11, 15], "symbol_roles": 1 },
                { "symbol": "scip-rust pkg repo#User", "range": [1, 27, 31], "symbol_roles": 8 }
              ],
              "symbols": [
                {
                  "symbol": "scip-rust pkg repo#User",
                  "display_name": "User",
                  "kind": "struct",
                  "relationships": []
                }
              ]
            }
          ]
        }"#,
    );

    let oversized_payload = format!(
        r#"{{
          "documents": [],
          "padding": "{}"
        }}"#,
        "x".repeat(4096)
    );
    write_scip_fixture(&workspace_root, "oversized.json", &oversized_payload);

    let server = server_for_workspace_root_with_max_file_bytes(&workspace_root, 120).await;
    let response = server
        .find_references(Parameters(FindReferencesParams {
            target: None,
            symbol: Some("User".to_owned()),
            repository_id: Some("repo-001".to_owned()),
            path: None,
            line: None,
            column: None,
            include_definition: Some(false),
            include_follow_up_structural: None,
            limit: Some(20),
            continuation: None,
            response_mode: Some(ResponseMode::Full),
        }))
        .await
        .expect("oversized SCIP artifact should retain partial precise references")
        .0;

    assert_eq!(response.matches.len(), 1);
    assert_eq!(response.matches[0].path, "src/lib.rs");
    assert_eq!(response.matches[0].line, 2);
    let note = response
        .note
        .as_ref()
        .expect("find_references should emit partial precision metadata");
    let note_json: serde_json::Value =
        serde_json::from_str(note).expect("find_references note should be valid JSON");
    assert_eq!(note_json["precision"], "precise_partial");
    assert_eq!(note_json["heuristic"], false);
    assert_eq!(note_json["precise"]["coverage"], "partial");
    assert_eq!(note_json["precise"]["artifacts_ingested"], 1);
    assert_eq!(note_json["precise"]["artifacts_failed"], 1);
    assert_eq!(
        note_json["precise"]["failed_artifacts"][0]["stage"],
        "artifact_budget_bytes"
    );
    assert!(
        note_json["precise"]["failed_artifacts"][0]["artifact_label"]
            .as_str()
            .unwrap_or_default()
            .ends_with(".frigg/scip/oversized.json")
    );

    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn find_references_falls_back_when_partial_precise_absence_is_non_authoritative() {
    let workspace_root = temp_workspace_root("find-references-partial-absence");
    let src_root = workspace_root.join("src");
    fs::create_dir_all(&src_root).expect("failed to create temporary fixture");
    fs::write(
        src_root.join("lib.rs"),
        "pub struct User;\n\
         pub fn create_user() -> User { User }\n",
    )
    .expect("failed to seed source fixture");
    write_scip_fixture(&workspace_root, "empty.json", r#"{ "documents": [] }"#);

    let oversized_payload = format!(
        r#"{{
          "documents": [],
          "padding": "{}"
        }}"#,
        "x".repeat(4096)
    );
    write_scip_fixture(&workspace_root, "oversized.json", &oversized_payload);

    let server = server_for_workspace_root_with_max_file_bytes(&workspace_root, 120).await;
    let response = server
        .find_references(Parameters(FindReferencesParams {
            target: None,
            symbol: Some("User".to_owned()),
            repository_id: Some("repo-001".to_owned()),
            path: None,
            line: None,
            column: None,
            include_definition: Some(false),
            include_follow_up_structural: None,
            limit: Some(20),
            continuation: None,
            response_mode: Some(ResponseMode::Full),
        }))
        .await
        .expect("partial precise absence should fall back heuristically")
        .0;

    assert!(
        !response.matches.is_empty(),
        "heuristic fallback should still return lexical references"
    );
    let note = response
        .note
        .as_ref()
        .expect("find_references should emit fallback metadata");
    let note_json: serde_json::Value =
        serde_json::from_str(note).expect("find_references note should be valid JSON");
    assert_eq!(note_json["precision"], "heuristic");
    assert_eq!(note_json["fallback_reason"], "precise_absent");
    assert_eq!(
        note_json["precise_absence_reason"],
        "precise_partial_non_authoritative_absence"
    );
    assert_eq!(note_json["precise"]["coverage"], "partial");
    assert_eq!(note_json["precise"]["artifacts_ingested"], 1);
    assert_eq!(note_json["precise"]["artifacts_failed"], 1);

    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn find_references_rejects_oversized_source_file_with_typed_timeout() {
    let workspace_root = temp_workspace_root("find-references-source-budget");
    let src_root = workspace_root.join("src");
    fs::create_dir_all(&src_root).expect("failed to create temporary fixture");
    fs::write(
        src_root.join("lib.rs"),
        "pub struct User;\n\
         pub fn create_user() -> User { User }\n\
         pub fn use_user() { let _ = User; }\n",
    )
    .expect("failed to seed temporary fixture source");
    fs::write(src_root.join("zzz_large.rs"), "x".repeat(256))
        .expect("failed to seed oversized source file");

    let server = server_for_workspace_root_with_max_file_bytes(&workspace_root, 8).await;
    let error = match server
        .find_references(Parameters(FindReferencesParams {
            target: None,
            symbol: Some("User".to_owned()),
            repository_id: Some("repo-001".to_owned()),
            path: None,
            line: None,
            column: None,
            include_definition: Some(false),
            include_follow_up_structural: None,
            limit: Some(20),
            continuation: None,
            response_mode: Some(ResponseMode::Full),
        }))
        .await
    {
        Ok(_) => panic!("oversized source file should return typed timeout"),
        Err(error) => error,
    };

    assert_eq!(error.code, ErrorCode::INTERNAL_ERROR);
    assert_eq!(error_code_tag(&error), Some("timeout"));
    assert_eq!(retryable_tag(&error), Some(true));
    assert_eq!(
        error
            .data
            .as_ref()
            .and_then(|value| value.get("budget_scope"))
            .and_then(|value| value.as_str()),
        Some("source")
    );
    assert_eq!(
        error
            .data
            .as_ref()
            .and_then(|value| value.get("budget_code"))
            .and_then(|value| value.as_str()),
        Some("source_file_bytes")
    );

    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn find_references_prefers_location_resolution_when_symbol_and_location_are_both_supplied() {
    let workspace_root = temp_workspace_root("find-references-location-precedence");
    let src_root = workspace_root.join("src");
    fs::create_dir_all(&src_root).expect("failed to create temporary fixture");
    fs::write(
        src_root.join("lib.php"),
        "<?php\nfunction alpha() {}\nfunction beta() {}\nalpha();\nbeta();\n",
    )
    .expect("failed to seed temporary fixture source");
    let server = server_for_workspace_root(&workspace_root).await;

    let response = server
        .find_references(Parameters(FindReferencesParams {
            symbol: Some("alpha".to_owned()),
            target: None,
            repository_id: Some("repo-001".to_owned()),
            path: Some("src/lib.php".to_owned()),
            line: Some(3),
            column: None,
            include_definition: Some(false),
            include_follow_up_structural: None,
            limit: Some(20),
            continuation: None,
            response_mode: Some(ResponseMode::Full),
        }))
        .await
        .expect("find_references should prefer location resolution")
        .0;

    assert_eq!(response.matches.len(), 1);
    assert_eq!(response.matches[0].symbol, "beta");
    assert_eq!(response.matches[0].path, "src/lib.php");
    assert_eq!(response.matches[0].line, 5);

    let note = response
        .note
        .as_ref()
        .expect("find_references should emit selection metadata");
    let note_json: serde_json::Value =
        serde_json::from_str(note).expect("find_references note should be valid JSON");
    assert_eq!(note_json["resolution_source"], "location_enclosing_symbol");
    assert_eq!(note_json["target_selection"]["selected_symbol"], "beta");

    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn find_references_resolves_location_only_requests() {
    let workspace_root = temp_workspace_root("find-references-location-only");
    let src_root = workspace_root.join("src");
    fs::create_dir_all(&src_root).expect("failed to create temporary fixture");
    fs::write(
        src_root.join("lib.php"),
        "<?php\nfunction alpha() {}\nfunction beta() {}\nalpha();\nbeta();\n",
    )
    .expect("failed to seed temporary fixture source");
    let server = server_for_workspace_root(&workspace_root).await;

    let response = server
        .find_references(Parameters(FindReferencesParams {
            symbol: None,
            target: None,
            repository_id: Some("repo-001".to_owned()),
            path: Some("src/lib.php".to_owned()),
            line: Some(3),
            column: None,
            include_definition: Some(false),
            include_follow_up_structural: None,
            limit: Some(20),
            continuation: None,
            response_mode: Some(ResponseMode::Full),
        }))
        .await
        .expect("find_references should resolve location-only requests")
        .0;

    assert_eq!(response.matches.len(), 1);
    assert_eq!(response.matches[0].symbol, "beta");
    assert_eq!(response.matches[0].path, "src/lib.php");
    assert_eq!(response.matches[0].line, 5);

    let note = response
        .note
        .as_ref()
        .expect("find_references should emit selection metadata");
    let note_json: serde_json::Value =
        serde_json::from_str(note).expect("find_references note should be valid JSON");
    assert_eq!(note_json["resolution_source"], "location_enclosing_symbol");
    assert_eq!(note_json["target_selection"]["selected_symbol"], "beta");

    cleanup_workspace_root(&workspace_root);
}

#[tokio::test]
async fn find_references_rejects_requests_without_symbol_or_location() {
    let server = server_for_fixture().await;
    let error = match server
        .find_references(Parameters(FindReferencesParams {
            target: None,
            symbol: None,
            repository_id: Some("repo-001".to_owned()),
            path: None,
            line: None,
            column: None,
            include_definition: Some(false),
            include_follow_up_structural: None,
            limit: Some(20),
            continuation: None,
            response_mode: Some(ResponseMode::Full),
        }))
        .await
    {
        Ok(_) => panic!("find_references should reject requests without a symbol or location"),
        Err(error) => error,
    };

    assert_eq!(error.code, ErrorCode::INVALID_PARAMS);
    assert_eq!(error_code_tag(&error), Some("invalid_params"));
    assert_eq!(retryable_tag(&error), Some(false));
    assert_eq!(
        error.message, "either `symbol` or (`path` + `line`) is required",
        "find_references should emit the typed invalid_params message when neither a symbol nor a location is provided"
    );
}
