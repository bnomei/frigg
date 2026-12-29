#![allow(clippy::panic)]

//! Regression tests for repository freshness scopes that drive response-cache eligibility.

use std::time::Instant;

use super::*;
use crate::mcp::types::{
    ResultIncompleteReason, SearchHybridParams, SearchHybridResponse, SearchSymbolParams,
    SearchSymbolResponse, SearchTextParams, WorkspaceGateAction, WorkspaceParams, ZeroHitReason,
};
use rmcp::ErrorData;

#[test]
fn read_only_tool_execution_context_scopes_session_repository_with_manifest_freshness() {
    let workspace_root = temp_workspace_root("read-only-tool-context-manifest-freshness");
    fs::create_dir_all(workspace_root.join("src"))
        .expect("failed to create workspace src directory");
    fs::write(workspace_root.join("src/lib.rs"), "pub struct User;\n")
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
    seed_manifest_snapshot(
        &workspace_root,
        &workspace.runtime_repository_id,
        "snapshot-001",
        &["src/lib.rs"],
    );
    server
        .adopt_workspace(&workspace, true)
        .expect("server should adopt known workspace");
    let repository_id = workspace.repository_id.clone();

    let context = server
        .scoped_read_only_tool_execution_context(
            "search_text",
            None,
            RepositoryResponseCacheFreshnessMode::ManifestOnly,
        )
        .expect("tool execution context should resolve current repository");

    assert_eq!(context.base.tool_name, "search_text");
    assert_eq!(context.base.repository_hint, None);
    assert_eq!(context.scoped_repository_ids, vec![repository_id]);
    assert_eq!(context.scoped_workspaces.len(), 1);
    assert!(
        context.cache_freshness.scopes.is_some(),
        "scoped execution context should capture cache freshness inputs"
    );

    let _ = fs::remove_dir_all(workspace_root);
}

#[test]
fn read_only_tool_execution_context_rejects_unknown_repository_hint() {
    let server = FriggMcpServer::new(fixture_config());
    let error = server
        .scoped_read_only_tool_execution_context(
            "search_text",
            Some("missing-repository".to_owned()),
            RepositoryResponseCacheFreshnessMode::ManifestOnly,
        )
        .expect_err("unknown repository hints should fail during execution scoping");

    assert_eq!(error.code, ErrorCode::RESOURCE_NOT_FOUND);
    let detail = error
        .data
        .as_ref()
        .expect("missing repository errors should include metadata");
    assert_eq!(
        detail.get("error_code"),
        Some(&Value::String("resource_not_found".to_owned()))
    );
}

#[test]
fn read_only_navigation_tool_execution_context_scopes_explicit_repository() {
    let workspace_root = temp_workspace_root("read-only-navigation-tool-context-freshness");
    fs::create_dir_all(workspace_root.join("src"))
        .expect("failed to create workspace src directory");
    fs::write(workspace_root.join("src/lib.rs"), "pub struct User;\n")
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
    seed_manifest_snapshot(
        &workspace_root,
        &workspace.runtime_repository_id,
        "snapshot-001",
        &["src/lib.rs"],
    );
    let repository_id = workspace.repository_id.clone();

    let context = server
        .scoped_read_only_tool_execution_context(
            "go_to_definition",
            Some(repository_id.clone()),
            RepositoryResponseCacheFreshnessMode::ManifestOnly,
        )
        .expect("navigation execution context should resolve explicit repository");

    assert_eq!(context.base.tool_name, "go_to_definition");
    assert_eq!(
        context.base.repository_hint.as_deref(),
        Some(repository_id.as_str())
    );
    assert_eq!(context.scoped_repository_ids, vec![repository_id]);
    assert!(
        context.cache_freshness.scopes.is_some(),
        "navigation execution context should capture cache freshness inputs"
    );

    let _ = fs::remove_dir_all(workspace_root);
}

#[test]
fn semantic_refresh_plan_detects_latest_snapshot_missing_active_model() {
    let workspace_root = temp_workspace_root("semantic-refresh-plan");
    fs::create_dir_all(workspace_root.join("src"))
        .expect("failed to create workspace src directory");
    fs::write(workspace_root.join("src/lib.rs"), "pub struct User;\n")
        .expect("failed to write source fixture");

    let mut config = FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
        .expect("workspace root must produce valid config");
    config.semantic_runtime = semantic_runtime_enabled_openai();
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

    seed_manifest_snapshot(
        &workspace_root,
        &workspace.runtime_repository_id,
        "snapshot-001",
        &["src/lib.rs"],
    );
    let storage = Storage::new(&workspace.db_path);
    storage
        .replace_semantic_embeddings_for_repository(
            &workspace.runtime_repository_id,
            "snapshot-001",
            "openai",
            "text-embedding-3-small",
            &[semantic_record(
                &workspace.runtime_repository_id,
                "snapshot-001",
                "src/lib.rs",
            )],
        )
        .expect("seed semantic embeddings should persist");
    seed_manifest_snapshot(
        &workspace_root,
        &workspace.runtime_repository_id,
        "snapshot-002",
        &["src/lib.rs"],
    );

    let plan = server
        .workspace_semantic_refresh_plan(&workspace)
        .expect("latest snapshot without active-model semantic rows should trigger refresh");
    assert_eq!(plan.latest_snapshot_id, "snapshot-002");
    assert_eq!(plan.reason, "semantic_snapshot_missing_for_active_model");

    server.maybe_spawn_workspace_runtime_prewarm(&workspace);
    let runtime = server.runtime_status_summary();
    let spawned_semantic_refresh = runtime
        .active_tasks
        .iter()
        .chain(runtime.recent_tasks.iter())
        .any(|task| {
            task.kind == RuntimeTaskKind::SemanticRefresh && task.phase == "semantic_attach_refresh"
        });
    assert!(
        spawned_semantic_refresh,
        "missing-active-model plan should spawn a semantic refresh during defer prewarm"
    );

    let _ = fs::remove_dir_all(workspace_root);
}

#[test]
fn semantic_attach_refresh_is_not_admitted_during_active_index_work() {
    let workspace_root = temp_workspace_root("semantic-refresh-active-index-admission");
    fs::create_dir_all(workspace_root.join("src"))
        .expect("failed to create workspace src directory");
    fs::write(workspace_root.join("src/lib.rs"), "pub struct User;\n")
        .expect("failed to write source fixture");

    let mut config = FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
        .expect("workspace root must produce valid config");
    config.semantic_runtime = semantic_runtime_enabled_openai();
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

    seed_manifest_snapshot(
        &workspace_root,
        &workspace.runtime_repository_id,
        "snapshot-001",
        &["src/lib.rs"],
    );
    Storage::new(&workspace.db_path)
        .replace_semantic_embeddings_for_repository(
            &workspace.runtime_repository_id,
            "snapshot-001",
            "openai",
            "text-embedding-3-small",
            &[semantic_record(
                &workspace.runtime_repository_id,
                "snapshot-001",
                "src/lib.rs",
            )],
        )
        .expect("seed semantic embeddings should persist");
    seed_manifest_snapshot(
        &workspace_root,
        &workspace.runtime_repository_id,
        "snapshot-002",
        &["src/lib.rs"],
    );
    let plan = server
        .workspace_semantic_refresh_plan(&workspace)
        .expect("latest snapshot without active-model semantic rows should trigger refresh");
    assert_eq!(plan.latest_snapshot_id, "snapshot-002");

    let active_task_id = server
        .runtime_state
        .runtime_task_registry
        .write()
        .expect("runtime task registry should not be poisoned")
        .start_task(
            RuntimeTaskKind::WorkspaceIndex,
            workspace.repository_id.clone(),
            "workspace_index",
            Some("active index".to_owned()),
        );

    server.maybe_spawn_workspace_runtime_prewarm(&workspace);
    let runtime = server.runtime_status_summary();
    let spawned_semantic_refresh = runtime
        .active_tasks
        .iter()
        .chain(runtime.recent_tasks.iter())
        .any(|task| {
            task.kind == RuntimeTaskKind::SemanticRefresh && task.phase == "semantic_attach_refresh"
        });
    assert!(
        !spawned_semantic_refresh,
        "semantic attach refresh must not be admitted while index work is active"
    );

    server
        .runtime_state
        .runtime_task_registry
        .write()
        .expect("runtime task registry should not be poisoned")
        .finish_task(&active_task_id, RuntimeTaskStatus::Succeeded, None);

    let _ = fs::remove_dir_all(workspace_root);
}

#[test]
fn semantic_attach_refresh_is_admitted_after_prepare_task_finishes() {
    let workspace_root = temp_workspace_root("semantic-refresh-after-prepare-finished");
    fs::create_dir_all(workspace_root.join("src"))
        .expect("failed to create workspace src directory");
    fs::write(workspace_root.join("src/lib.rs"), "pub struct User;\n")
        .expect("failed to write source fixture");

    let mut config = FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
        .expect("workspace root must produce valid config");
    config.semantic_runtime = semantic_runtime_enabled_openai();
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

    seed_manifest_snapshot(
        &workspace_root,
        &workspace.runtime_repository_id,
        "snapshot-001",
        &["src/lib.rs"],
    );
    Storage::new(&workspace.db_path)
        .replace_semantic_embeddings_for_repository(
            &workspace.runtime_repository_id,
            "snapshot-001",
            "openai",
            "text-embedding-3-small",
            &[semantic_record(
                &workspace.runtime_repository_id,
                "snapshot-001",
                "src/lib.rs",
            )],
        )
        .expect("seed semantic embeddings should persist");
    seed_manifest_snapshot(
        &workspace_root,
        &workspace.runtime_repository_id,
        "snapshot-002",
        &["src/lib.rs"],
    );

    let mut prepare_guard = server
        .try_start_repository_runtime_task(
            &workspace,
            RuntimeTaskKind::WorkspacePrepare,
            "workspace_prepare",
            Some("prepare before prewarm".to_owned()),
        )
        .expect("prepare guard should start for regression setup");
    prepare_guard.finish(RuntimeTaskStatus::Succeeded, None);

    server.maybe_spawn_workspace_runtime_prewarm(&workspace);
    let runtime = server.runtime_status_summary();
    let spawned_semantic_refresh = runtime
        .active_tasks
        .iter()
        .chain(runtime.recent_tasks.iter())
        .any(|task| {
            task.kind == RuntimeTaskKind::SemanticRefresh && task.phase == "semantic_attach_refresh"
        });
    assert!(
        spawned_semantic_refresh,
        "workspace_prepare must finish its guard before spawning semantic attach refresh"
    );

    let _ = fs::remove_dir_all(workspace_root);
}

#[test]
fn repository_response_cache_freshness_returns_ready_manifest_scope() {
    let workspace_root = temp_workspace_root("response-cache-freshness-ready");
    fs::create_dir_all(workspace_root.join("src"))
        .expect("failed to create workspace src directory");
    fs::write(workspace_root.join("src/lib.rs"), "pub struct User;\n")
        .expect("failed to write source fixture");

    let server = FriggMcpServer::new_with_runtime_options(
        FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
            .expect("workspace root must produce valid config"),
        false,
    );
    let workspace = server
        .known_workspaces()
        .into_iter()
        .next()
        .expect("server should register workspace");
    seed_manifest_snapshot(
        &workspace_root,
        &workspace.runtime_repository_id,
        "snapshot-001",
        &["src/lib.rs"],
    );

    let freshness = server
        .repository_response_cache_freshness(
            std::slice::from_ref(&workspace),
            RepositoryResponseCacheFreshnessMode::ManifestOnly,
        )
        .expect("manifest freshness should compute");

    let scopes = freshness
        .scopes
        .as_ref()
        .expect("ready manifest snapshot should be cacheable");
    assert_eq!(scopes.len(), 1);
    assert_eq!(scopes[0].repository_id, workspace.repository_id);
    assert_eq!(scopes[0].snapshot_id, "snapshot-001");
    assert_eq!(scopes[0].semantic_state, None);
    assert_eq!(
        freshness.basis.get("cacheable").and_then(Value::as_bool),
        Some(true)
    );
    assert_eq!(
        freshness
            .basis
            .pointer("/repositories/0/manifest")
            .and_then(Value::as_str),
        Some("ready")
    );
    assert_eq!(
        freshness
            .basis
            .pointer("/repositories/0/dirty_root")
            .and_then(Value::as_bool),
        Some(false)
    );
    let runtime_contract = freshness
        .basis
        .get("runtime_cache_contract")
        .and_then(Value::as_array)
        .expect("runtime cache contract should be present in freshness basis");
    assert!(runtime_contract.iter().any(|entry| {
        entry.get("family").and_then(Value::as_str) == Some("validated_manifest_candidate")
            && entry.pointer("/budget/max_entries") == Some(&Value::Null)
    }));
    assert_eq!(runtime_contract.len(), 1);

    let _ = fs::remove_dir_all(workspace_root);
}

#[test]
fn repository_response_cache_freshness_marks_dirty_root_uncacheable() {
    let workspace_root = temp_workspace_root("response-cache-freshness-dirty-root");
    fs::create_dir_all(workspace_root.join("src"))
        .expect("failed to create workspace src directory");
    fs::write(workspace_root.join("src/lib.rs"), "pub struct Dirty;\n")
        .expect("failed to write source fixture");

    let server = FriggMcpServer::new_with_runtime_options(
        FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
            .expect("workspace root must produce valid config"),
        false,
    );
    let workspace = server
        .known_workspaces()
        .into_iter()
        .next()
        .expect("server should register workspace");
    seed_manifest_snapshot(
        &workspace_root,
        &workspace.runtime_repository_id,
        "snapshot-001",
        &["src/lib.rs"],
    );
    server
        .runtime_state
        .validated_manifest_candidate_cache
        .write()
        .expect("validated manifest candidate cache should not be poisoned")
        .mark_dirty_root(&workspace.root);

    let freshness = server
        .repository_response_cache_freshness(
            &[workspace],
            RepositoryResponseCacheFreshnessMode::ManifestOnly,
        )
        .expect("manifest freshness should compute");

    assert!(
        freshness.scopes.is_none(),
        "dirty roots must mark response freshness uncacheable even when the latest snapshot is still valid"
    );
    assert_eq!(
        freshness.basis.get("cacheable").and_then(Value::as_bool),
        Some(false)
    );
    assert_eq!(
        freshness
            .basis
            .pointer("/repositories/0/manifest")
            .and_then(Value::as_str),
        Some("ready")
    );
    assert_eq!(
        freshness
            .basis
            .pointer("/repositories/0/dirty_root")
            .and_then(Value::as_bool),
        Some(true)
    );

    let _ = fs::remove_dir_all(workspace_root);
}

#[test]
fn repository_response_cache_freshness_marks_missing_snapshot_uncacheable() {
    let workspace_root = temp_workspace_root("response-cache-freshness-missing");
    fs::create_dir_all(workspace_root.join("src"))
        .expect("failed to create workspace src directory");
    fs::write(workspace_root.join("src/lib.rs"), "pub struct Missing;\n")
        .expect("failed to write source fixture");

    let server = FriggMcpServer::new_with_runtime_options(
        FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
            .expect("workspace root must produce valid config"),
        false,
    );
    let workspace = server
        .known_workspaces()
        .into_iter()
        .next()
        .expect("server should register workspace");
    let db_path = crate::storage::ensure_provenance_db_parent_dir(&workspace_root)
        .expect("provenance db parent dir should be creatable for missing-snapshot test");
    Storage::new(db_path)
        .initialize()
        .expect("storage should initialize for missing-snapshot freshness checks");

    let freshness = server
        .repository_response_cache_freshness(
            &[workspace],
            RepositoryResponseCacheFreshnessMode::ManifestOnly,
        )
        .expect("manifest freshness should compute");

    assert!(
        freshness.scopes.is_none(),
        "missing manifest snapshots must mark response freshness uncacheable"
    );
    assert_eq!(
        freshness.basis.get("cacheable").and_then(Value::as_bool),
        Some(false)
    );
    assert_eq!(
        freshness
            .basis
            .pointer("/repositories/0/manifest")
            .and_then(Value::as_str),
        Some("missing_snapshot")
    );
    assert_eq!(
        freshness
            .basis
            .pointer("/repositories/0/dirty_root")
            .and_then(Value::as_bool),
        Some(false)
    );
    assert_eq!(
        freshness
            .basis
            .pointer("/repositories/0/cacheable_reason")
            .and_then(Value::as_str),
        Some("missing_snapshot")
    );
    assert_eq!(
        freshness
            .basis
            .pointer("/repositories/0/candidate_source")
            .and_then(Value::as_str),
        Some("live_walk")
    );
    assert_eq!(
        freshness
            .basis
            .pointer("/repositories/0/using_live_walk")
            .and_then(Value::as_bool),
        Some(true)
    );
    assert_eq!(
        freshness
            .basis
            .pointer("/repositories/0/recommended_client_behavior")
            .and_then(Value::as_str),
        Some("continue_using_frigg_live_fallback")
    );

    let _ = fs::remove_dir_all(workspace_root);
}

#[test]
fn repository_response_cache_freshness_marks_stale_snapshot_uncacheable() {
    let workspace_root = temp_workspace_root("response-cache-freshness-stale");
    fs::create_dir_all(workspace_root.join("src"))
        .expect("failed to create workspace src directory");
    let source_path = workspace_root.join("src/lib.rs");
    fs::write(&source_path, "pub struct Stale;\n").expect("failed to write source fixture");

    let server = FriggMcpServer::new_with_runtime_options(
        FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
            .expect("workspace root must produce valid config"),
        false,
    );
    let workspace = server
        .known_workspaces()
        .into_iter()
        .next()
        .expect("server should register workspace");
    seed_manifest_snapshot(
        &workspace_root,
        &workspace.runtime_repository_id,
        "snapshot-001",
        &["src/lib.rs"],
    );
    rewrite_fixture_file_with_mtime_tick(&source_path, "pub struct StaleAfterEdit;\n");

    let freshness = server
        .repository_response_cache_freshness(
            &[workspace],
            RepositoryResponseCacheFreshnessMode::ManifestOnly,
        )
        .expect("manifest freshness should compute");

    assert!(
        freshness.scopes.is_none(),
        "stale manifest snapshots must mark response freshness uncacheable"
    );
    assert_eq!(
        freshness.basis.get("cacheable").and_then(Value::as_bool),
        Some(false)
    );
    assert_eq!(
        freshness
            .basis
            .pointer("/repositories/0/manifest")
            .and_then(Value::as_str),
        Some("stale_snapshot")
    );
    assert_eq!(
        freshness
            .basis
            .pointer("/repositories/0/dirty_root")
            .and_then(Value::as_bool),
        Some(false)
    );
    assert_eq!(
        freshness
            .basis
            .pointer("/repositories/0/cacheable_reason")
            .and_then(Value::as_str),
        Some("stale_snapshot")
    );
    assert_eq!(
        freshness
            .basis
            .pointer("/repositories/0/candidate_source")
            .and_then(Value::as_str),
        Some("live_walk")
    );
    assert_eq!(
        freshness
            .basis
            .pointer("/repositories/0/using_live_walk")
            .and_then(Value::as_bool),
        Some(true)
    );
    assert_eq!(
        freshness
            .basis
            .pointer("/repositories/0/recommended_client_behavior")
            .and_then(Value::as_str),
        Some("continue_using_frigg_live_fallback")
    );

    let _ = fs::remove_dir_all(workspace_root);
}

#[test]
fn repository_response_cache_freshness_includes_semantic_scope_metadata() {
    let workspace_root = temp_workspace_root("response-cache-freshness-semantic-aware");
    fs::create_dir_all(workspace_root.join("src"))
        .expect("failed to create workspace src directory");
    fs::write(workspace_root.join("src/lib.rs"), "pub struct Semantic;\n")
        .expect("failed to write source fixture");

    let mut config = FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
        .expect("workspace root must produce valid config");
    config.semantic_runtime = semantic_runtime_enabled_openai();
    let server = FriggMcpServer::new_with_runtime_options(config, false);
    let workspace = server
        .known_workspaces()
        .into_iter()
        .next()
        .expect("server should register workspace");
    seed_manifest_snapshot(
        &workspace_root,
        &workspace.runtime_repository_id,
        "snapshot-001",
        &["src/lib.rs"],
    );
    Storage::new(&workspace.db_path)
        .replace_semantic_embeddings_for_repository(
            &workspace.runtime_repository_id,
            "snapshot-001",
            "openai",
            "text-embedding-3-small",
            &[semantic_record(
                &workspace.runtime_repository_id,
                "snapshot-001",
                "src/lib.rs",
            )],
        )
        .expect("semantic embeddings should persist");

    let freshness = server
        .repository_response_cache_freshness(
            std::slice::from_ref(&workspace),
            RepositoryResponseCacheFreshnessMode::SemanticAware,
        )
        .expect("semantic-aware freshness should compute");

    let scopes = freshness
        .scopes
        .as_ref()
        .expect("ready semantic snapshot should remain cacheable");
    assert_eq!(scopes.len(), 1);
    assert_eq!(scopes[0].repository_id, workspace.repository_id);
    assert_eq!(scopes[0].snapshot_id, "snapshot-001");
    assert_eq!(scopes[0].semantic_state.as_deref(), Some("ready"));
    assert_eq!(scopes[0].semantic_provider.as_deref(), Some("openai"));
    assert_eq!(
        scopes[0].semantic_model.as_deref(),
        Some("text-embedding-3-small")
    );
    assert_eq!(
        freshness
            .basis
            .pointer("/repositories/0/semantic")
            .and_then(Value::as_str),
        Some("ready")
    );

    let _ = fs::remove_dir_all(workspace_root);
}

#[tokio::test(flavor = "current_thread")]
async fn semantic_aware_response_freshness_recomputes_after_refresh_invalidation() {
    let workspace_root = temp_workspace_root("response-cache-freshness-semantic-invalidation");
    fs::create_dir_all(workspace_root.join("src"))
        .expect("failed to create workspace src directory");
    fs::write(workspace_root.join("src/lib.rs"), "pub struct Semantic;\n")
        .expect("failed to write source fixture");

    let mut config = FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
        .expect("workspace root must produce valid config");
    config.watch = WatchConfig {
        mode: WatchMode::On,
        debounce_ms: 25,
        retry_ms: 100,
        ..WatchConfig::default()
    };
    config.semantic_runtime = semantic_runtime_enabled_openai();

    let runtime_task_registry = Arc::new(RwLock::new(RuntimeTaskRegistry::new()));
    let validated_manifest_candidate_cache =
        Arc::new(RwLock::new(ValidatedManifestCandidateCache::default()));
    let server = FriggMcpServer::new_with_runtime(
        config.clone(),
        RuntimeProfile::StdioAttached,
        true,
        Arc::clone(&runtime_task_registry),
        Arc::clone(&validated_manifest_candidate_cache),
    );
    let workspace = server
        .known_workspaces()
        .into_iter()
        .next()
        .expect("server should register workspace");
    seed_manifest_snapshot(
        &workspace_root,
        &workspace.runtime_repository_id,
        "snapshot-001",
        &["src/lib.rs"],
    );

    let mut watch_config = config.clone();
    watch_config.semantic_runtime = SemanticRuntimeConfig::default();
    let runtime = Arc::new(
        maybe_start_watch_runtime(
            &watch_config,
            RuntimeTransportKind::Stdio,
            Arc::clone(&runtime_task_registry),
            Arc::clone(&validated_manifest_candidate_cache),
            None,
        )
        .expect("watch runtime should start")
        .expect("watch runtime should be enabled"),
    );
    server.set_watch_runtime(Some(Arc::clone(&runtime)));
    runtime
        .acquire_lease(&workspace)
        .expect("runtime should watch the workspace");

    let missing = server
        .repository_response_cache_freshness(
            std::slice::from_ref(&workspace),
            RepositoryResponseCacheFreshnessMode::SemanticAware,
        )
        .expect("semantic-aware freshness should compute");
    assert_eq!(
        missing
            .basis
            .pointer("/repositories/0/semantic")
            .and_then(Value::as_str),
        Some("missing_for_active_model")
    );
    assert_eq!(
        server
            .cache_state
            .repository_response_freshness_cache
            .read()
            .expect("response freshness cache should not be poisoned")
            .len(),
        1,
        "watch-backed semantic freshness should cache while no refresh is active"
    );

    Storage::new(&workspace.db_path)
        .replace_semantic_embeddings_for_repository(
            &workspace.runtime_repository_id,
            "snapshot-001",
            "openai",
            "text-embedding-3-small",
            &[semantic_record(
                &workspace.runtime_repository_id,
                "snapshot-001",
                "src/lib.rs",
            )],
        )
        .expect("semantic refresh should persist embeddings");

    // A precise generator reads the sources and can run for minutes. What was validated before it
    // started stays valid, so requests must not read every file again.
    let collect_symbols = || {
        server
            .collect_repository_symbol_corpus(
                workspace.repository_id.clone(),
                workspace.runtime_repository_id.clone(),
                workspace.root.clone(),
            )
            .expect("symbols should be collected");
        let cache = validated_manifest_candidate_cache
            .read()
            .expect("validated manifest candidate cache should not be poisoned");
        cache.stats().hits
    };
    let hits_before_generation = collect_symbols();
    let mut generation = RuntimeTaskGuard::start(
        Arc::clone(&runtime_task_registry),
        RuntimeTaskKind::PreciseGenerate,
        workspace.repository_id.clone(),
        "precise_generation",
        None,
    );
    assert_eq!(collect_symbols(), hits_before_generation + 1);
    let during_generation = server
        .repository_response_cache_freshness(
            std::slice::from_ref(&workspace),
            RepositoryResponseCacheFreshnessMode::SemanticAware,
        )
        .expect("freshness should be available during precise generation");
    assert_eq!(during_generation.basis, missing.basis);
    generation.finish(RuntimeTaskStatus::Succeeded, None);

    let mut task_guard = RuntimeTaskGuard::start(
        Arc::clone(&runtime_task_registry),
        RuntimeTaskKind::SemanticRefresh,
        workspace.repository_id.clone(),
        "semantic_attach_refresh",
        Some("test semantic refresh".to_owned()),
    );
    let active = server
        .repository_response_cache_freshness(
            std::slice::from_ref(&workspace),
            RepositoryResponseCacheFreshnessMode::SemanticAware,
        )
        .expect("active semantic freshness should compute");
    assert_eq!(
        active
            .basis
            .pointer("/repositories/0/semantic")
            .and_then(Value::as_str),
        Some("ready"),
        "active semantic refresh must bypass the stale cached missing state"
    );
    assert_eq!(
        active
            .basis
            .pointer("/repositories/0/refresh_in_progress")
            .and_then(Value::as_bool),
        Some(true)
    );
    assert_eq!(
        active.basis.get("cacheable").and_then(Value::as_bool),
        Some(false)
    );
    assert_eq!(
        active
            .basis
            .pointer("/repositories/0/cacheable_reason")
            .and_then(Value::as_str),
        Some("refresh_in_progress")
    );
    assert_eq!(
        active
            .basis
            .pointer("/repositories/0/recommended_client_behavior")
            .and_then(Value::as_str),
        Some("requery_after_refresh")
    );
    assert!(
        active.scopes.is_none(),
        "freshness should not cache while semantic refresh metadata is changing"
    );

    task_guard.finish(RuntimeTaskStatus::Succeeded, None);
    server.invalidate_repository_response_freshness_cache(&workspace.repository_id);
    let ready = server
        .repository_response_cache_freshness(
            std::slice::from_ref(&workspace),
            RepositoryResponseCacheFreshnessMode::SemanticAware,
        )
        .expect("ready semantic freshness should compute after invalidation");
    assert_eq!(
        ready
            .basis
            .pointer("/repositories/0/semantic")
            .and_then(Value::as_str),
        Some("ready")
    );
    assert_eq!(
        ready
            .basis
            .pointer("/repositories/0/refresh_in_progress")
            .and_then(Value::as_bool),
        Some(false)
    );
    let scopes = ready
        .scopes
        .as_ref()
        .expect("ready semantic freshness should be cacheable after refresh completion");
    assert_eq!(scopes[0].semantic_state.as_deref(), Some("ready"));

    drop(runtime);
    tokio::time::sleep(Duration::from_millis(25)).await;
    let _ = fs::remove_dir_all(workspace_root);
}

#[tokio::test(flavor = "current_thread")]
async fn semantic_refresh_function_invalidates_response_freshness_cache() {
    let workspace_root = temp_workspace_root("semantic-refresh-function-invalidates-freshness");
    fs::create_dir_all(workspace_root.join("src"))
        .expect("failed to create workspace src directory");
    fs::write(workspace_root.join("src/lib.rs"), "pub struct Semantic;\n")
        .expect("failed to write source fixture");

    let mut config = FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
        .expect("workspace root must produce valid config");
    config.watch = WatchConfig {
        mode: WatchMode::On,
        debounce_ms: 25,
        retry_ms: 100,
        ..WatchConfig::default()
    };

    let runtime_task_registry = Arc::new(RwLock::new(RuntimeTaskRegistry::new()));
    let validated_manifest_candidate_cache =
        Arc::new(RwLock::new(ValidatedManifestCandidateCache::default()));
    let server = FriggMcpServer::new_with_runtime(
        config.clone(),
        RuntimeProfile::StdioAttached,
        true,
        Arc::clone(&runtime_task_registry),
        Arc::clone(&validated_manifest_candidate_cache),
    );
    let workspace = server
        .known_workspaces()
        .into_iter()
        .next()
        .expect("server should register workspace");
    seed_manifest_snapshot(
        &workspace_root,
        &workspace.runtime_repository_id,
        "snapshot-001",
        &["src/lib.rs"],
    );

    let runtime = Arc::new(
        maybe_start_watch_runtime(
            &config,
            RuntimeTransportKind::Stdio,
            Arc::clone(&runtime_task_registry),
            Arc::clone(&validated_manifest_candidate_cache),
            None,
        )
        .expect("watch runtime should start")
        .expect("watch runtime should be enabled"),
    );
    server.set_watch_runtime(Some(Arc::clone(&runtime)));
    runtime
        .acquire_lease(&workspace)
        .expect("runtime should watch the workspace");

    let cached = server
        .repository_response_cache_freshness(
            std::slice::from_ref(&workspace),
            RepositoryResponseCacheFreshnessMode::ManifestOnly,
        )
        .expect("manifest freshness should compute");
    assert!(
        cached.scopes.is_some(),
        "watch-backed manifest freshness should be cacheable before refresh"
    );
    assert_eq!(
        server
            .cache_state
            .repository_response_freshness_cache
            .read()
            .expect("response freshness cache should not be poisoned")
            .len(),
        1
    );

    let plan = crate::mcp::server_cache::WorkspaceSemanticRefreshPlan {
        latest_snapshot_id: "snapshot-001".to_owned(),
        reason: "test_refresh",
    };
    server
        .refresh_workspace_semantic_snapshot_with_plan(&workspace, &plan)
        .expect("disabled semantic runtime should still run lexical refresh");

    assert!(
        server
            .cache_state
            .repository_response_freshness_cache
            .read()
            .expect("response freshness cache should not be poisoned")
            .is_empty(),
        "semantic refresh production path should invalidate cached response freshness"
    );

    drop(runtime);
    tokio::time::sleep(Duration::from_millis(25)).await;
    let _ = fs::remove_dir_all(workspace_root);
}

#[tokio::test(flavor = "current_thread")]
async fn notify_dropped_invalidation_recomputes_response_freshness_as_dirty_root() {
    let workspace_root = temp_workspace_root("notify-dropped-recomputes-freshness");
    fs::create_dir_all(workspace_root.join("src"))
        .expect("failed to create workspace src directory");
    fs::write(
        workspace_root.join("src/lib.rs"),
        "pub struct NotifyDropped;\n",
    )
    .expect("failed to write source fixture");

    let mut config = FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
        .expect("workspace root must produce valid config");
    config.watch = WatchConfig {
        mode: WatchMode::On,
        debounce_ms: 500,
        retry_ms: 100,
        ..WatchConfig::default()
    };

    let runtime_task_registry = Arc::new(RwLock::new(RuntimeTaskRegistry::new()));
    let validated_manifest_candidate_cache =
        Arc::new(RwLock::new(ValidatedManifestCandidateCache::default()));
    let server = FriggMcpServer::new_with_runtime(
        config.clone(),
        RuntimeProfile::StdioAttached,
        true,
        Arc::clone(&runtime_task_registry),
        Arc::clone(&validated_manifest_candidate_cache),
    );
    let workspace = server
        .known_workspaces()
        .into_iter()
        .next()
        .expect("server should register workspace");
    fs::create_dir_all(
        workspace
            .db_path
            .parent()
            .expect("workspace db path should have a parent directory"),
    )
    .expect("workspace db parent should be creatable");
    crate::indexer::index_repository_with_runtime_config(
        &workspace.runtime_repository_id,
        &workspace.root,
        &workspace.db_path,
        crate::indexer::IndexMode::Full,
        &SemanticRuntimeConfig::default(),
        &SemanticRuntimeCredentials::from_process_env(),
    )
    .expect("fixture index should seed a ready manifest snapshot");

    let runtime = Arc::new(
        maybe_start_watch_runtime(
            &config,
            RuntimeTransportKind::Stdio,
            Arc::clone(&runtime_task_registry),
            Arc::clone(&validated_manifest_candidate_cache),
            Some(server.repository_cache_invalidation_callback()),
        )
        .expect("watch runtime should start")
        .expect("watch runtime should be enabled"),
    );
    server.set_watch_runtime(Some(Arc::clone(&runtime)));
    runtime
        .acquire_lease(&workspace)
        .expect("runtime should watch the workspace");

    let cached = server
        .repository_response_cache_freshness(
            std::slice::from_ref(&workspace),
            RepositoryResponseCacheFreshnessMode::ManifestOnly,
        )
        .expect("ready manifest freshness should compute");
    assert!(
        cached.scopes.is_some(),
        "ready watch-backed freshness should cache before notify drops"
    );
    assert_eq!(
        cached
            .basis
            .pointer("/repositories/0/dirty_root")
            .and_then(Value::as_bool),
        Some(false)
    );
    assert_eq!(
        server
            .cache_state
            .repository_response_freshness_cache
            .read()
            .expect("response freshness cache should not be poisoned")
            .len(),
        1
    );

    runtime.inject_test_notify_dropped("test notify overflow");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    loop {
        let cache_empty = server
            .cache_state
            .repository_response_freshness_cache
            .read()
            .expect("response freshness cache should not be poisoned")
            .is_empty();
        let dirty_root = validated_manifest_candidate_cache
            .read()
            .expect("validated manifest candidate cache should not be poisoned")
            .is_dirty_root(&workspace.root);
        if cache_empty && dirty_root {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "dropped notify should invalidate cached freshness and mark the root dirty"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    let dirty = server
        .repository_response_cache_freshness(
            std::slice::from_ref(&workspace),
            RepositoryResponseCacheFreshnessMode::ManifestOnly,
        )
        .expect("dirty manifest freshness should recompute after dropped notify");
    assert_eq!(
        dirty.basis.get("cacheable").and_then(Value::as_bool),
        Some(false)
    );
    assert_eq!(
        dirty
            .basis
            .pointer("/repositories/0/dirty_root")
            .and_then(Value::as_bool),
        Some(true)
    );
    assert_eq!(
        dirty
            .basis
            .pointer("/repositories/0/cacheable_reason")
            .and_then(Value::as_str),
        Some("dirty_root")
    );
    assert_eq!(
        dirty
            .basis
            .pointer("/repositories/0/using_live_walk")
            .and_then(Value::as_bool),
        Some(true)
    );

    drop(runtime);
    tokio::time::sleep(Duration::from_millis(25)).await;
    let _ = fs::remove_dir_all(workspace_root);
}

#[tokio::test(flavor = "current_thread")]
async fn failed_index_completion_invalidation_recomputes_response_freshness() {
    let workspace_root = temp_workspace_root("failed-index-completion-recomputes-freshness");
    fs::create_dir_all(workspace_root.join("src"))
        .expect("failed to create workspace src directory");
    fs::write(workspace_root.join("src/lib.rs"), "pub struct Semantic;\n")
        .expect("failed to write source fixture");

    let mut config = FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
        .expect("workspace root must produce valid config");
    config.watch = WatchConfig {
        mode: WatchMode::On,
        debounce_ms: 25,
        retry_ms: 100,
        ..WatchConfig::default()
    };
    config.semantic_runtime = semantic_runtime_enabled_openai();

    let runtime_task_registry = Arc::new(RwLock::new(RuntimeTaskRegistry::new()));
    let validated_manifest_candidate_cache =
        Arc::new(RwLock::new(ValidatedManifestCandidateCache::default()));
    let server = FriggMcpServer::new_with_runtime(
        config.clone(),
        RuntimeProfile::StdioAttached,
        true,
        Arc::clone(&runtime_task_registry),
        Arc::clone(&validated_manifest_candidate_cache),
    );
    let workspace = server
        .known_workspaces()
        .into_iter()
        .next()
        .expect("server should register workspace");
    seed_manifest_snapshot(
        &workspace_root,
        &workspace.runtime_repository_id,
        "snapshot-001",
        &["src/lib.rs"],
    );

    let mut watch_config = config.clone();
    watch_config.semantic_runtime = SemanticRuntimeConfig::default();
    let runtime = Arc::new(
        maybe_start_watch_runtime(
            &watch_config,
            RuntimeTransportKind::Stdio,
            Arc::clone(&runtime_task_registry),
            Arc::clone(&validated_manifest_candidate_cache),
            None,
        )
        .expect("watch runtime should start")
        .expect("watch runtime should be enabled"),
    );
    server.set_watch_runtime(Some(Arc::clone(&runtime)));
    runtime
        .acquire_lease(&workspace)
        .expect("runtime should watch the workspace");

    let missing = server
        .repository_response_cache_freshness(
            std::slice::from_ref(&workspace),
            RepositoryResponseCacheFreshnessMode::SemanticAware,
        )
        .expect("semantic-aware freshness should compute");
    assert_eq!(
        missing
            .basis
            .pointer("/repositories/0/semantic")
            .and_then(Value::as_str),
        Some("missing_for_active_model")
    );
    assert_eq!(
        server
            .cache_state
            .repository_response_freshness_cache
            .read()
            .expect("response freshness cache should not be poisoned")
            .len(),
        1
    );

    Storage::new(&workspace.db_path)
        .replace_semantic_embeddings_for_repository(
            &workspace.runtime_repository_id,
            "snapshot-001",
            "openai",
            "text-embedding-3-small",
            &[semantic_record(
                &workspace.runtime_repository_id,
                "snapshot-001",
                "src/lib.rs",
            )],
        )
        .expect("failed-after-write fixture should persist semantic rows");
    let callback = server.repository_cache_invalidation_callback();
    callback(
        &workspace.repository_id,
        RepositoryCacheInvalidation::Unknown,
    );

    let ready = server
        .repository_response_cache_freshness(
            std::slice::from_ref(&workspace),
            RepositoryResponseCacheFreshnessMode::SemanticAware,
        )
        .expect("semantic-aware freshness should recompute after failed completion invalidation");
    assert_eq!(
        ready
            .basis
            .pointer("/repositories/0/semantic")
            .and_then(Value::as_str),
        Some("ready"),
        "failed index completion invalidation must prevent stale cached semantic freshness"
    );

    drop(runtime);
    tokio::time::sleep(Duration::from_millis(25)).await;
    let _ = fs::remove_dir_all(workspace_root);
}

/// A repository of 400 files in which an index run has stored the symbols of the first 100. Each
/// file declares one function `parsed_…`, which the stored rows call `stored_…`, so an answer tells
/// where its symbols come from.
struct FirstIndex {
    root: PathBuf,
    server: FriggMcpServer,
    repository_id: String,
    task_id: String,
    /// Path, key and symbols of the files whose turn is still to come.
    coming_rows: Vec<(String, String, Vec<u8>)>,
}

impl FirstIndex {
    fn start(test_name: &str) -> Self {
        let root = temp_workspace_root(test_name);
        fs::create_dir_all(root.join("src")).expect("source directory");
        for file in 0..400 {
            fs::write(
                root.join(format!("src/file_{file:03}.rs")),
                format!("pub fn parsed_{file:03}() {{}}\n"),
            )
            .expect("source file");
        }
        let server = FriggMcpServer::new(
            FriggConfig::from_workspace_roots(vec![root.clone()]).expect("valid config"),
        );
        let workspace = server.known_workspaces().remove(0);
        server
            .adopt_workspace(&workspace, true)
            .expect("adopt the workspace");
        let db_path =
            crate::storage::ensure_provenance_db_parent_dir(&root).expect("storage directory");
        Storage::new(&db_path).initialize().expect("storage");
        crate::indexer::index_repository_with_runtime_config(
            &workspace.runtime_repository_id,
            &root,
            &db_path,
            IndexMode::Full,
            &SemanticRuntimeConfig::default(),
            &SemanticRuntimeCredentials::default(),
        )
        .expect("index the repository");

        let database = rusqlite::Connection::open(&db_path).expect("open storage");
        let changed = database
            .execute(
                "UPDATE source_facts
                 SET facts = CAST(replace(CAST(facts AS TEXT), 'parsed_', 'stored_') AS BLOB)",
                [],
            )
            .expect("mark stored symbols");
        assert_eq!(changed, 400);
        let is_coming = "path >= 'src/file_100.rs'";
        let coming_rows = database
            .prepare(&format!(
                "SELECT path, content_key, facts FROM source_facts WHERE {is_coming}"
            ))
            .and_then(|mut rows| {
                rows.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
                    .collect::<Result<Vec<_>, _>>()
            })
            .expect("read stored symbols");
        database
            .execute_batch(&format!(
                "DELETE FROM source_facts WHERE {is_coming}; DELETE FROM current_facts WHERE {is_coming};
                 DELETE FROM retrieval_projection_head;"
            ))
            .expect("go back to the middle of the run");

        let task_id = server
            .runtime_state
            .runtime_task_registry
            .write()
            .expect("task registry")
            .start_task(
                RuntimeTaskKind::WorkspaceIndex,
                workspace.repository_id.clone(),
                "attach_index_ensure",
                None,
            );
        Self {
            root,
            server,
            repository_id: workspace.repository_id,
            task_id,
            coming_rows,
        }
    }

    /// Stores all rows at once, as an index run does with a batch.
    fn store_coming_rows(&self) {
        let mut storage =
            rusqlite::Connection::open(self.root.join(".frigg/storage.sqlite3")).expect("storage");
        let database = storage.transaction().expect("transaction");
        let id = database
            .query_row("SELECT repository_id FROM snapshot", [], |row| {
                row.get::<_, String>(0)
            })
            .expect("repository of the snapshot");
        for (path, key, facts) in &self.coming_rows {
            database
                .execute(
                    "INSERT INTO source_facts (repository_id, path, content_key, facts)
                     VALUES (?1, ?2, ?3, ?4)",
                    (&id, path, key, facts),
                )
                .expect("store symbols");
            database
                .execute(
                    "INSERT INTO current_facts (repository_id, path, content_key, facts_id)
                     VALUES (?1, ?2, ?3, ?4)",
                    (&id, path, key, database.last_insert_rowid()),
                )
                .expect("name them as the current ones");
        }
        database.commit().expect("commit");
    }

    fn end_run(&self, status: RuntimeTaskStatus) {
        self.server
            .runtime_state
            .runtime_task_registry
            .write()
            .expect("task registry")
            .finish_task(&self.task_id, status, None);
    }

    async fn search(&self, query: &str) -> SearchSymbolResponse {
        let params = SearchSymbolParams {
            query: query.to_owned(),
            repository_id: Some(self.repository_id.clone()),
            limit: Some(1),
            ..SearchSymbolParams::default()
        };
        let answer = self.server.search_symbol(Parameters(params)).await;
        answer.expect("an answer in time").0
    }

    async fn rank(&self, query: &str) -> SearchHybridResponse {
        let params = SearchHybridParams {
            query: query.to_owned(),
            repository_id: Some(self.repository_id.clone()),
            ..SearchHybridParams::default()
        };
        let answer = self.server.search_hybrid(Parameters(params)).await;
        answer.expect("an answer in time").0
    }

    async fn total(&self, query: &str) -> Option<usize> {
        self.search(query).await.completeness.total
    }
}

impl Drop for FirstIndex {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[tokio::test]
async fn answers_during_the_first_index_say_that_results_can_be_missing() {
    let index = FirstIndex::start("first-index-gaps");

    let status = index
        .server
        .workspace(Parameters(WorkspaceParams::default()))
        .await
        .expect("status")
        .0;
    assert!(status.index_hint.is_some());
    assert_eq!(status.recommended_action, Some(WorkspaceGateAction::Ready));
    let fresh = status.fresh_enough_for.expect("list of fresh tools");
    assert!(fresh.contains(&"read_file".to_owned()));
    assert!(!fresh.contains(&"search_symbol".to_owned()));
    assert!(!fresh.contains(&"go_to_definition".to_owned()));

    let asked = Instant::now();
    let (stored, coming) = tokio::join!(index.search("stored_099"), index.search("parsed_100"));
    // Each of them waits for the run, but not one after the other.
    assert!(asked.elapsed() < Duration::from_secs(5));
    assert_eq!(stored.matches.len(), 1);
    assert!(coming.matches.is_empty());
    assert_eq!(
        coming.recovery.zero_hit_reason,
        Some(ZeroHitReason::IndexNotReady)
    );
    for answer in [&stored, &coming] {
        assert!(!answer.completeness.complete);
        assert_eq!(answer.completeness.total, None);
        assert_eq!(
            answer.completeness.incomplete_reasons,
            [ResultIncompleteReason::IndexIsBeingWritten]
        );
        assert!(answer.recovery.message.is_some());
    }

    // It ranks without the rows that the run stores at its end.
    let ranked = index.rank("stored_099").await;
    assert_eq!(
        ranked.completeness.incomplete_reasons,
        [
            ResultIncompleteReason::RankedDiscovery,
            ResultIncompleteReason::IndexIsBeingWritten
        ]
    );
    assert!(ranked.recovery.announces_index());

    // Nobody stores the other symbols any more, so the next question must not get the old answer.
    index.end_run(RuntimeTaskStatus::Failed);
    let coming = index.search("parsed_100").await;
    assert_eq!(coming.matches.len(), 1);
    assert!(coming.completeness.complete);
    assert_eq!(coming.recovery.message, None);
    assert!(!index.rank("stored_099").await.recovery.announces_index());
    assert_eq!(index.total("parsed_").await, Some(300));
}

/// Embeddings alone keep an index task active for minutes, and without a watcher an edited file stays
/// unindexed until the next `workspace` call.
#[tokio::test]
async fn searches_can_be_continued_during_index_runs_and_after_edits() {
    let index = FirstIndex::start("pages-without-cache");
    let page = async |continuation: Option<&String>| {
        let params = SearchTextParams {
            query: "pub fn".to_owned(),
            repository_id: Some(index.repository_id.clone()),
            limit: Some(30),
            continuation: continuation.cloned(),
            ..SearchTextParams::default()
        };
        let answer = index.server.search_text(Parameters(params)).await?.0;
        let paths = answer.matches.into_iter().map(|row| row.path).collect();
        Ok::<(Vec<String>, String), ErrorData>((
            paths,
            answer.completeness.continuation.expect("400 rows match"),
        ))
    };
    let files = |range: std::ops::Range<usize>| {
        range
            .map(|file| format!("src/file_{file:03}.rs"))
            .collect::<Vec<_>>()
    };

    let (paths, during_run) = page(None).await.expect("first page");
    assert_eq!(paths, files(0..30));
    let (paths, _) = page(Some(&during_run)).await.expect("second page");
    assert_eq!(paths, files(30..60));
    index.end_run(RuntimeTaskStatus::Succeeded);
    let (paths, _) = page(Some(&during_run))
        .await
        .expect("the files are the same");
    assert_eq!(paths, files(30..60));

    for number in 1..=2 {
        let (_, before_edit) = page(None).await.expect("first page");
        fs::write(
            index.root.join("src/file_000.rs"),
            format!(
                "pub fn edited() {{}}\n{}",
                "pub fn more() {}\n".repeat(number)
            ),
        )
        .expect("edit");
        let error = page(Some(&before_edit)).await.expect_err("rows have moved");
        assert_eq!(
            error.data.expect("details")["continuation"]["code"],
            "STALE_CONTINUATION"
        );
    }
    let (_, after_edit) = page(None).await.expect("first page");
    let (paths, _) = page(Some(&after_edit)).await.expect("second page");
    assert_eq!(paths, files(28..58));
}

/// Nothing but the first call of the next server can notice that a killed run left an index without
/// search data, when no watcher runs.
#[tokio::test]
async fn the_first_call_repeats_a_stopped_index_run_and_answers_say_so() {
    let index = FirstIndex::start("stopped-index");
    index.end_run(RuntimeTaskStatus::Failed);
    let start_server = || {
        FriggMcpServer::new(
            FriggConfig::from_workspace_roots(vec![index.root.clone()]).expect("valid config"),
        )
    };
    let announces_index = async |server: &FriggMcpServer| {
        let params = SearchHybridParams {
            query: "parsed_099".to_owned(),
            ..SearchHybridParams::default()
        };
        let answer = server.search_hybrid(Parameters(params)).await;
        answer
            .expect("an answer in time")
            .0
            .recovery
            .announces_index()
    };
    let is_writing = async |server: &FriggMcpServer| {
        let status = server.workspace(Parameters(WorkspaceParams::default()));
        status.await.expect("status").0.index_hint.is_some()
    };

    // The new runs cannot store anything while this transaction is open.
    let database =
        rusqlite::Connection::open(index.root.join(".frigg/storage.sqlite3")).expect("storage");
    database.execute_batch("BEGIN IMMEDIATE").expect("lock");
    let asked = start_server();
    assert!(announces_index(&asked).await);
    let asked_without_session = start_server().without_session();
    assert!(announces_index(&asked_without_session).await);
    let opened = start_server();
    assert!(is_writing(&opened).await);
    assert!(announces_index(&opened).await);
    database.execute_batch("COMMIT").expect("unlock");

    for server in [&asked, &asked_without_session, &opened] {
        while is_writing(server).await {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(!announces_index(server).await);
    }
    let workspace = index.server.known_workspaces().remove(0);
    assert!(FriggMcpServer::newest_searchable_snapshot(&workspace).is_some());
}

#[tokio::test]
async fn a_waiting_symbol_search_takes_what_the_index_run_stores_instead_of_parsing() {
    let index = FirstIndex::start("first-index-arrives");

    let (total, ()) = tokio::join!(index.total("stored_"), async {
        tokio::time::sleep(Duration::from_millis(500)).await;
        index.store_coming_rows();
    });
    assert_eq!(total, Some(400));
    assert_eq!(index.total("parsed_").await, Some(0));

    index.end_run(RuntimeTaskStatus::Succeeded);
    assert_eq!(index.total("stored_").await, Some(400));
}
