//! Regression tests for hybrid semantic-channel ranking across docs, runtime, test, and contract witness surfaces.

use super::*;
use crate::manifest_validation::with_listed_files;
use crate::searcher::{ProjectionStoreService, SearchRepositoryId};

#[test]
fn hybrid_ranking_semantic_channel_surfaces_docs_runtime_and_tests_witnesses() -> FriggResult<()> {
    let root = temp_workspace_root("hybrid-semantic-doc-runtime-tests");
    prepare_workspace(
        &root,
        &[
            (
                "contracts/errors.md",
                "invalid_params typed error public docs contract\n",
            ),
            (
                "crates/cli/src/mcp/server.rs",
                "invalid_params runtime helper\n",
            ),
            (
                "crates/cli/tests/tool_handlers.rs",
                "invalid_params tests coverage\n",
            ),
        ],
    )?;
    seed_semantic_embeddings(
        &root,
        "repo-001",
        "snapshot-001",
        &[
            semantic_record(
                "repo-001",
                "snapshot-001",
                "contracts/errors.md",
                0,
                vec![1.0, 0.0],
            ),
            semantic_record(
                "repo-001",
                "snapshot-001",
                "crates/cli/src/mcp/server.rs",
                0,
                vec![0.95, 0.05],
            ),
            semantic_record(
                "repo-001",
                "snapshot-001",
                "crates/cli/tests/tool_handlers.rs",
                0,
                vec![0.90, 0.10],
            ),
        ],
    )?;

    let mut config = FriggConfig::from_workspace_roots(vec![root.clone()])?;
    config.semantic_runtime = semantic_runtime_enabled(false);
    let searcher = TextSearcher::new(config);
    let credentials = SemanticRuntimeCredentials {
        openai_api_key: Some("test-openai-key".to_owned()),
        gemini_api_key: None,
        openai_compat_api_key: None,
    };
    let semantic_executor = MockSemanticQueryEmbeddingExecutor::success(vec![1.0, 0.0]);

    let output = searcher.search_hybrid_with_filters_using_executor(
        SearchHybridQuery {
            query: "trace invalid_params typed error from public docs to runtime helper and tests"
                .to_owned(),
            limit: 5,
            weights: HybridChannelWeights::default(),
            semantic: Some(true),
        },
        SearchFilters::default(),
        &credentials,
        &semantic_executor,
    )?;
    let paths = output
        .matches
        .iter()
        .map(|entry| entry.document.path.as_str())
        .collect::<Vec<_>>();

    assert_eq!(output.note.semantic_status, HybridSemanticStatus::Ok);
    assert!(paths.contains(&"contracts/errors.md"));
    assert!(paths.contains(&"crates/cli/src/mcp/server.rs"));
    assert!(paths.contains(&"crates/cli/tests/tool_handlers.rs"));

    cleanup_workspace(&root);
    Ok(())
}

#[test]
fn hybrid_semantic_uses_runtime_repository_id_override_for_storage() -> FriggResult<()> {
    let root = temp_workspace_root("hybrid-semantic-runtime-repository-id");
    prepare_workspace(
        &root,
        &[(
            "src/lib.rs",
            "pub fn runtime_repository_id_marker() { let _ = \"needle\"; }\n",
        )],
    )?;
    let runtime_repository_id = crate::domain::model::stable_repository_id_for_root(&root).0;
    seed_semantic_embeddings(
        &root,
        &runtime_repository_id,
        "snapshot-runtime",
        &[semantic_record(
            &runtime_repository_id,
            "snapshot-runtime",
            "src/lib.rs",
            0,
            vec![1.0, 0.0],
        )],
    )?;

    let mut config = FriggConfig::from_workspace_roots(vec![root.clone()])?;
    config.semantic_runtime = semantic_runtime_enabled(false);
    let searcher = TextSearcher::new(config).with_repository_ids(vec![SearchRepositoryId {
        repository_id: "public-id".to_owned(),
        storage_repository_id: runtime_repository_id.clone(),
    }]);

    let candidate_universe = searcher.build_candidate_universe_with_attribution(
        &SearchTextQuery {
            query: String::new(),
            path_regex: None,
            limit: 10,
        },
        &normalize_search_filters(SearchFilters::default())?,
    );
    assert_eq!(candidate_universe.manifest_backed_repository_count, 1);
    assert_eq!(
        candidate_universe.universe.repositories[0].repository_id,
        "public-id"
    );
    assert_eq!(
        candidate_universe.universe.repositories[0]
            .snapshot_id
            .as_deref(),
        Some("snapshot-runtime")
    );

    let output = searcher.search_hybrid_with_filters_using_executor(
        SearchHybridQuery {
            query: "needle runtime repository id".to_owned(),
            limit: 5,
            weights: HybridChannelWeights::default(),
            semantic: Some(true),
        },
        SearchFilters::default(),
        &SemanticRuntimeCredentials {
            openai_api_key: Some("test-openai-key".to_owned()),
            gemini_api_key: None,
            openai_compat_api_key: None,
        },
        &MockSemanticQueryEmbeddingExecutor::success(vec![1.0, 0.0]),
    )?;

    assert_eq!(output.note.semantic_status, HybridSemanticStatus::Ok);
    assert_eq!(output.note.semantic_candidate_count, 1);
    assert!(output.note.semantic_reason.is_none());
    assert!(
        output.matches.iter().any(|matched| {
            matched.document.repository_id == "public-id"
                && matched.document.path == "src/lib.rs"
                && matched.semantic_score > 0.0
        }),
        "semantic matches should be loaded from rows stored under the runtime repository id"
    );

    cleanup_workspace(&root);
    Ok(())
}

#[test]
fn hybrid_ranking_semantic_ok_still_expands_lexical_recall_for_underfilled_queries()
-> FriggResult<()> {
    let root = temp_workspace_root("hybrid-semantic-ok-lexical-recall");
    prepare_workspace(
        &root,
        &[
            (
                "contracts/tools/v1/README.md",
                "tool surface profile core extended_only tools/list contract\n",
            ),
            (
                "crates/cli/src/mcp/tool_surface.rs",
                "ToolSurfaceProfile::Core ToolSurfaceProfile::Extended runtime gating\n",
            ),
            (
                "crates/cli/tests/tool_surface_parity.rs",
                "runtime_tool_surface_parity tests\n",
            ),
        ],
    )?;
    seed_semantic_embeddings(
        &root,
        "repo-001",
        "snapshot-001",
        &[
            semantic_record(
                "repo-001",
                "snapshot-001",
                "contracts/tools/v1/README.md",
                0,
                vec![0.0, 1.0],
            ),
            semantic_record(
                "repo-001",
                "snapshot-001",
                "crates/cli/src/mcp/tool_surface.rs",
                0,
                vec![1.0, 0.0],
            ),
            semantic_record(
                "repo-001",
                "snapshot-001",
                "crates/cli/tests/tool_surface_parity.rs",
                0,
                vec![0.95, 0.05],
            ),
        ],
    )?;

    let mut config = FriggConfig::from_workspace_roots(vec![root.clone()])?;
    config.semantic_runtime = semantic_runtime_enabled(false);
    let searcher = TextSearcher::new(config);
    let credentials = SemanticRuntimeCredentials {
        openai_api_key: Some("test-openai-key".to_owned()),
        gemini_api_key: None,
        openai_compat_api_key: None,
    };
    let semantic_executor = MockSemanticQueryEmbeddingExecutor::success(vec![1.0, 0.0]);

    let output = searcher.search_hybrid_with_filters_using_executor(
            SearchHybridQuery {
                query:
                    "which MCP tools are core versus extended and where is tool surface gating enforced in runtime docs and tests"
                        .to_owned(),
                limit: 4,
                weights: HybridChannelWeights::default(),
                semantic: Some(true),
            },
            SearchFilters::default(),
            &credentials,
            &semantic_executor,
        )?;
    let paths = output
        .matches
        .iter()
        .map(|entry| entry.document.path.as_str())
        .collect::<Vec<_>>();

    assert_eq!(output.note.semantic_status, HybridSemanticStatus::Ok);
    assert_eq!(output.note.semantic_candidate_count, 3);
    assert_eq!(output.note.semantic_hit_count, 2);
    assert!(output.note.semantic_match_count >= 2);
    assert!(output.note.semantic_enabled);
    assert!(paths.contains(&"crates/cli/src/mcp/tool_surface.rs"));
    assert!(paths.contains(&"crates/cli/tests/tool_surface_parity.rs"));
    assert!(
        paths.contains(&"contracts/tools/v1/README.md"),
        "underfilled natural-language queries should still pull in tool-contract docs via lexical expansion when semantic retrieval is healthy; got {paths:?}"
    );

    cleanup_workspace(&root);
    Ok(())
}

#[test]
fn hybrid_ranking_semantic_hit_count_tracks_retained_documents_not_raw_chunks() -> FriggResult<()> {
    let root = temp_workspace_root("hybrid-semantic-retained-hit-count");
    prepare_workspace(
        &root,
        &[
            (
                "src/relevant.rs",
                "pub fn relevant() { let _ = \"needle\"; }\n",
            ),
            (
                "src/secondary.rs",
                "pub fn secondary() { let _ = \"needle\"; }\n",
            ),
            ("src/noisy.rs", "pub fn noisy() { let _ = \"needle\"; }\n"),
        ],
    )?;
    seed_semantic_embeddings(
        &root,
        "repo-001",
        "snapshot-001",
        &[
            semantic_record(
                "repo-001",
                "snapshot-001",
                "src/relevant.rs",
                0,
                vec![1.0, 0.0],
            ),
            semantic_record(
                "repo-001",
                "snapshot-001",
                "src/relevant.rs",
                1,
                vec![0.82, 0.02],
            ),
            semantic_record(
                "repo-001",
                "snapshot-001",
                "src/secondary.rs",
                0,
                vec![0.69, 0.72],
            ),
            semantic_record(
                "repo-001",
                "snapshot-001",
                "src/noisy.rs",
                0,
                vec![0.41, 0.91],
            ),
        ],
    )?;

    let mut config = FriggConfig::from_workspace_roots(vec![root.clone()])?;
    config.semantic_runtime = semantic_runtime_enabled(false);
    let searcher = TextSearcher::new(config);
    let output = searcher.search_hybrid_with_filters_using_executor(
        SearchHybridQuery {
            query: "needle".to_owned(),
            limit: 5,
            weights: HybridChannelWeights::default(),
            semantic: Some(true),
        },
        SearchFilters::default(),
        &SemanticRuntimeCredentials {
            openai_api_key: Some("test-openai-key".to_owned()),
            gemini_api_key: None,
            openai_compat_api_key: None,
        },
        &MockSemanticQueryEmbeddingExecutor::success(vec![1.0, 0.0]),
    )?;

    assert_eq!(output.note.semantic_status, HybridSemanticStatus::Ok);
    assert_eq!(
        output.note.semantic_candidate_count, 4,
        "semantic_candidate_count should expose the broader raw semantic chunk pool"
    );
    assert_eq!(
        output.note.semantic_hit_count, 1,
        "semantic_hit_count should reflect retained semantic documents, not raw chunk count"
    );
    assert_eq!(output.matches[0].document.path, "src/relevant.rs");
    assert!(output.note.semantic_match_count >= 1);

    cleanup_workspace(&root);
    Ok(())
}

#[test]
fn hybrid_ranking_semantic_request_reuses_request_scoped_storage_context_but_still_eagerly_hydrates_chunks()
-> FriggResult<()> {
    let root = temp_workspace_root("hybrid-semantic-storage-churn-hydration");
    prepare_workspace(
        &root,
        &[
            (
                "src/relevant.rs",
                "pub fn relevant() { let _ = \"needle\"; }\n",
            ),
            (
                "src/secondary.rs",
                "pub fn secondary() { let _ = \"needle\"; }\n",
            ),
            ("src/noisy.rs", "pub fn noisy() { let _ = \"needle\"; }\n"),
        ],
    )?;
    let mut records = vec![
        semantic_record(
            "repo-001",
            "snapshot-001",
            "src/relevant.rs",
            0,
            vec![1.0, 0.0],
        ),
        semantic_record(
            "repo-001",
            "snapshot-001",
            "src/relevant.rs",
            1,
            vec![0.82, 0.02],
        ),
        semantic_record(
            "repo-001",
            "snapshot-001",
            "src/secondary.rs",
            0,
            vec![0.69, 0.72],
        ),
        semantic_record(
            "repo-001",
            "snapshot-001",
            "src/noisy.rs",
            0,
            vec![0.41, 0.91],
        ),
    ];
    records[0].content_text = "relevant semantic chunk alpha ".repeat(24);
    records[1].content_text = "relevant semantic chunk beta ".repeat(20);
    records[2].content_text = "secondary semantic chunk gamma ".repeat(18);
    records[3].content_text = "noisy semantic chunk delta ".repeat(16);
    let expected_payload_bytes = records
        .iter()
        .map(|record| record.content_text.len())
        .sum::<usize>();
    seed_semantic_embeddings(&root, "repo-001", "snapshot-001", &records)?;

    let mut config = FriggConfig::from_workspace_roots(vec![root.clone()])?;
    config.semantic_runtime = semantic_runtime_enabled(false);
    let searcher = TextSearcher::new(config);
    reset_semantic_read_trace();
    let output = searcher.search_hybrid_with_filters_using_executor(
        SearchHybridQuery {
            query: "needle".to_owned(),
            limit: 5,
            weights: HybridChannelWeights::default(),
            semantic: Some(true),
        },
        SearchFilters::default(),
        &SemanticRuntimeCredentials {
            openai_api_key: Some("test-openai-key".to_owned()),
            gemini_api_key: None,
            openai_compat_api_key: None,
        },
        &MockSemanticQueryEmbeddingExecutor::success(vec![1.0, 0.0]),
    )?;
    let trace = snapshot_semantic_read_trace();

    assert_eq!(output.note.semantic_status, HybridSemanticStatus::Ok);
    assert_eq!(output.note.semantic_candidate_count, 4);
    assert_eq!(output.note.semantic_hit_count, 1);
    assert_eq!(
        trace.read_context_opens, 1,
        "one semantic request should open exactly one semantic read context for readiness, top-k, and hydration stages: {trace:?}"
    );
    assert!(
        trace.open_connection_calls >= trace.read_context_opens,
        "semantic read-context opens should be a subset of the total storage opens seen across the broader hybrid query: {trace:?}"
    );
    assert_eq!(
        trace.readiness_checks, 1,
        "semantic request should perform exactly one hot-path readiness parity check per repository"
    );
    assert_eq!(
        trace.membership_probes, 0,
        "semantic request should no longer perform one membership probe per scanned vector candidate"
    );
    assert_eq!(
        trace.payload_load_calls, 1,
        "semantic request should still batch one retained-payload hydration call"
    );
    assert_eq!(
        trace.payload_rows_loaded, 2,
        "semantic request should now hydrate only the retained semantic chunk payloads"
    );
    assert!(
        trace.payload_text_bytes_loaded < expected_payload_bytes,
        "semantic request should no longer load full chunk text for the entire semantic candidate pool"
    );
    assert!(
        trace.payload_rows_loaded > output.note.semantic_hit_count,
        "semantic request may still hydrate more than one chunk per retained semantic document"
    );

    cleanup_workspace(&root);
    Ok(())
}

#[test]
fn hybrid_ranking_semantic_unavailable_without_corpus_still_expands_lexical_recall()
-> FriggResult<()> {
    let root = temp_workspace_root("hybrid-semantic-unavailable-lexical-recall");
    prepare_workspace(
        &root,
        &[
            (
                "src/config.rs",
                "pub fn resolve_config_path() {\n\
                     let precedence = \"cli then env then file\";\n\
                     }\n",
            ),
            (
                "src/main.rs",
                "pub fn load_config() {\n\
                     let config_loaded = true;\n\
                     }\n",
            ),
        ],
    )?;

    let mut config = FriggConfig::from_workspace_roots(vec![root.clone()])?;
    config.semantic_runtime = semantic_runtime_enabled(false);
    let searcher = TextSearcher::new(config);
    let credentials = SemanticRuntimeCredentials {
        openai_api_key: Some("test-openai-key".to_owned()),
        gemini_api_key: None,
        openai_compat_api_key: None,
    };
    let semantic_executor = MockSemanticQueryEmbeddingExecutor::success(vec![1.0, 0.0]);

    let output = searcher.search_hybrid_with_filters_using_executor(
        SearchHybridQuery {
            query: "Where is config loaded and what is the precedence?".to_owned(),
            limit: 5,
            weights: HybridChannelWeights::default(),
            semantic: Some(true),
        },
        SearchFilters::default(),
        &credentials,
        &semantic_executor,
    )?;
    let paths = output
        .matches
        .iter()
        .map(|entry| entry.document.path.as_str())
        .collect::<Vec<_>>();

    assert_eq!(
        output.note.semantic_status,
        HybridSemanticStatus::Unavailable
    );
    assert_eq!(output.note.semantic_hit_count, 0);
    assert_eq!(output.note.semantic_match_count, 0);
    assert!(!output.note.semantic_enabled);
    assert!(
        output
            .note
            .semantic_reason
            .as_deref()
            .is_some_and(|reason| reason.contains("no semantic storage database")),
        "unavailable note should explain that no semantic storage database exists"
    );
    assert!(
        !output.matches.is_empty(),
        "semantic-unavailable hybrid search should still recover lexical matches when the semantic channel cannot run against a corpus"
    );
    assert!(paths.contains(&"src/config.rs"));
    assert!(paths.contains(&"src/main.rs"));

    cleanup_workspace(&root);
    Ok(())
}

#[test]
fn hybrid_ranking_semantic_ok_empty_channel_when_active_index_is_filtered_out() -> FriggResult<()> {
    let root = temp_workspace_root("hybrid-semantic-ok-filtered-empty-channel");
    prepare_workspace(
        &root,
        &[("src/lib.rs", "pub fn rust_only() { let _ = \"needle\"; }\n")],
    )?;
    seed_manifest_snapshot(&root, "repo-001", "snapshot-001", &["src/lib.rs"])?;
    seed_semantic_embeddings(
        &root,
        "repo-001",
        "snapshot-001",
        &[semantic_record(
            "repo-001",
            "snapshot-001",
            "src/lib.rs",
            0,
            vec![1.0, 0.0],
        )],
    )?;

    let mut config = FriggConfig::from_workspace_roots(vec![root.clone()])?;
    config.semantic_runtime = semantic_runtime_enabled(false);
    let searcher = TextSearcher::new(config);
    let credentials = SemanticRuntimeCredentials {
        openai_api_key: Some("test-openai-key".to_owned()),
        gemini_api_key: None,
        openai_compat_api_key: None,
    };
    let semantic_executor = MockSemanticQueryEmbeddingExecutor::success(vec![1.0, 0.0]);

    let output = searcher.search_hybrid_with_filters_using_executor(
        SearchHybridQuery {
            query: "needle".to_owned(),
            limit: 5,
            weights: HybridChannelWeights::default(),
            semantic: Some(true),
        },
        SearchFilters {
            repository_id: None,
            language: Some("php".to_owned()),
            include_hidden: true,
        },
        &credentials,
        &semantic_executor,
    )?;

    assert_eq!(output.note.semantic_status, HybridSemanticStatus::Ok);
    assert_eq!(output.note.semantic_hit_count, 0);
    assert_eq!(output.note.semantic_match_count, 0);
    assert!(!output.note.semantic_enabled);
    assert!(output.note.semantic_reason.is_none());
    assert!(
        output.matches.is_empty(),
        "language-filtered semantic search should be allowed to return an empty but healthy result set"
    );

    cleanup_workspace(&root);
    Ok(())
}

#[test]
fn hybrid_ranking_semantic_reports_unsupported_language_filter_as_unavailable() -> FriggResult<()> {
    let root = temp_workspace_root("hybrid-semantic-unsupported-language-filter");
    prepare_workspace(
        &root,
        &[("src/lib.rs", "pub fn rust_only() { let _ = \"needle\"; }\n")],
    )?;
    seed_manifest_snapshot(&root, "repo-001", "snapshot-001", &["src/lib.rs"])?;
    seed_semantic_embeddings(
        &root,
        "repo-001",
        "snapshot-001",
        &[semantic_record(
            "repo-001",
            "snapshot-001",
            "src/lib.rs",
            0,
            vec![1.0, 0.0],
        )],
    )?;

    let mut config = FriggConfig::from_workspace_roots(vec![root.clone()])?;
    config.semantic_runtime = semantic_runtime_enabled(false);
    let searcher = TextSearcher::new(config);
    let credentials = SemanticRuntimeCredentials {
        openai_api_key: Some("test-openai-key".to_owned()),
        gemini_api_key: None,
        openai_compat_api_key: None,
    };
    let semantic_executor = MockSemanticQueryEmbeddingExecutor::success(vec![1.0, 0.0]);

    let output = searcher.search_hybrid_with_filters_using_executor(
        SearchHybridQuery {
            query: "needle".to_owned(),
            limit: 5,
            weights: HybridChannelWeights::default(),
            semantic: Some(true),
        },
        SearchFilters {
            repository_id: None,
            language: Some("typescript".to_owned()),
            include_hidden: true,
        },
        &credentials,
        &semantic_executor,
    )?;

    assert_eq!(
        output.note.semantic_status,
        HybridSemanticStatus::Unavailable
    );
    assert!(!output.note.semantic_enabled);
    assert_eq!(output.note.semantic_hit_count, 0);
    assert_eq!(output.note.semantic_match_count, 0);
    assert_eq!(
        output.note.semantic_reason.as_deref(),
        Some("requested language filter 'typescript' does not support semantic_chunking")
    );
    assert!(
        output.matches.is_empty(),
        "unsupported semantic language filters should skip semantic retrieval and keep the result set bounded"
    );

    cleanup_workspace(&root);
    Ok(())
}

#[test]
fn hybrid_ranking_semantic_channel_falls_back_to_older_snapshot_when_latest_manifest_lacks_embeddings()
-> FriggResult<()> {
    let root = temp_workspace_root("hybrid-semantic-fallback-split-snapshot");
    prepare_workspace(
        &root,
        &[
            (
                "src/current.rs",
                "// semantic excerpt for src/current.rs\npub fn current() { let _ = \"semantic needle\"; }\n",
            ),
            (
                "src/deleted.rs",
                "// semantic excerpt for src/deleted.rs\npub fn deleted() { let _ = \"semantic needle\"; }\n",
            ),
        ],
    )?;
    seed_semantic_embeddings(
        &root,
        "repo-001",
        "snapshot-001",
        &[
            semantic_record(
                "repo-001",
                "snapshot-001",
                "src/current.rs",
                0,
                vec![1.0, 0.0],
            ),
            semantic_record(
                "repo-001",
                "snapshot-001",
                "src/deleted.rs",
                0,
                vec![0.95, 0.05],
            ),
        ],
    )?;
    fs::remove_file(root.join("src/deleted.rs")).map_err(FriggError::Io)?;
    seed_manifest_snapshot(&root, "repo-001", "snapshot-002", &["src/current.rs"])?;

    let mut config = FriggConfig::from_workspace_roots(vec![root.clone()])?;
    config.semantic_runtime = semantic_runtime_enabled(false);
    let searcher = TextSearcher::new(config);
    let credentials = SemanticRuntimeCredentials {
        openai_api_key: Some("test-openai-key".to_owned()),
        gemini_api_key: None,
        openai_compat_api_key: None,
    };
    let semantic_executor = MockSemanticQueryEmbeddingExecutor::success(vec![1.0, 0.0]);

    let output = searcher.search_hybrid_with_filters_using_executor(
        SearchHybridQuery {
            query: "semantic needle".to_owned(),
            limit: 5,
            weights: HybridChannelWeights::default(),
            semantic: Some(true),
        },
        SearchFilters::default(),
        &credentials,
        &semantic_executor,
    )?;
    let paths = output
        .matches
        .iter()
        .map(|entry| entry.document.path.as_str())
        .collect::<Vec<_>>();

    assert_eq!(output.note.semantic_status, HybridSemanticStatus::Degraded);
    assert!(output.note.semantic_enabled);
    assert!(output.note.semantic_hit_count >= 1);
    assert!(output.note.semantic_match_count >= 1);
    assert!(
        output
            .note
            .semantic_reason
            .as_deref()
            .is_some_and(|reason| {
                reason.contains("snapshot-002")
                    && reason.contains("snapshot-001")
                    && reason.contains("using semantic fallback snapshot")
            }),
        "degraded semantic fallback should name both the latest manifest snapshot and the fallback semantic snapshot"
    );
    assert!(
        paths.contains(&"src/current.rs"),
        "current manifest path should remain visible when semantic fallback is active: {paths:?}"
    );
    assert!(
        !paths.contains(&"src/deleted.rs"),
        "paths removed from the latest manifest must not resurface when semantic storage is unavailable: {paths:?}"
    );
    assert!(
        output
            .matches
            .iter()
            .any(|entry| { entry.document.path == "src/current.rs" && entry.semantic_score > 0.0 }),
        "semantic fallback should retain a positive semantic score for surviving latest-manifest paths"
    );

    cleanup_workspace(&root);
    Ok(())
}

#[test]
fn hybrid_ranking_semantic_disabled_expands_lexical_recall_for_multi_token_queries()
-> FriggResult<()> {
    let root = temp_workspace_root("hybrid-semantic-disabled-lexical-recall");
    prepare_workspace(
        &root,
        &[
            (
                "playbooks/hybrid-search-context-retrieval.md",
                "semantic runtime strict failure note metadata\n",
            ),
            (
                "src/lib.rs",
                "pub fn strict_failure_note() {\n\
                     let semantic_status = \"strict_failure\";\n\
                     let semantic_reason = \"runtime metadata\";\n\
                     }\n",
            ),
        ],
    )?;

    let searcher = TextSearcher::new(FriggConfig::from_workspace_roots(vec![root.clone()])?);
    let output = searcher.search_hybrid_with_filters_using_executor(
        SearchHybridQuery {
            query: "semantic runtime strict failure note metadata".to_owned(),
            limit: 5,
            weights: HybridChannelWeights::default(),
            semantic: Some(true),
        },
        SearchFilters::default(),
        &SemanticRuntimeCredentials::default(),
        &PanicSemanticQueryEmbeddingExecutor,
    )?;

    assert_eq!(output.note.semantic_status, HybridSemanticStatus::Disabled);
    assert!(
        output
            .matches
            .iter()
            .any(|entry| entry.document.path == "src/lib.rs"),
        "tokenized lexical recall should include source evidence even when phrase-literal match is doc-only"
    );
    assert_eq!(
        output.matches[0].document.path, "src/lib.rs",
        "source evidence should outrank playbook self-reference in lexical-only fallback mode"
    );

    cleanup_workspace(&root);
    Ok(())
}

#[test]
fn hybrid_ranking_semantic_disabled_literal_floor_recovers_snake_case_only_matches()
-> FriggResult<()> {
    let root = temp_workspace_root("hybrid-semantic-disabled-literal-floor");
    prepare_workspace(
        &root,
        &[(
            "src/lib.rs",
            "pub fn strict_failure_note() {\n\
                 let semantic_status = \"strict_failure\";\n\
                 }\n",
        )],
    )?;

    let searcher = TextSearcher::new(FriggConfig::from_workspace_roots(vec![root.clone()])?);
    let output = searcher.search_hybrid_with_filters_using_executor(
        SearchHybridQuery {
            query: "strict semantic failure".to_owned(),
            limit: 5,
            weights: HybridChannelWeights::default(),
            semantic: Some(true),
        },
        SearchFilters::default(),
        &SemanticRuntimeCredentials::default(),
        &PanicSemanticQueryEmbeddingExecutor,
    )?;

    assert_eq!(output.note.semantic_status, HybridSemanticStatus::Disabled);
    assert!(
        !output.matches.is_empty(),
        "token literal floor should avoid empty degraded hybrid responses"
    );
    assert_eq!(output.matches[0].document.path, "src/lib.rs");

    cleanup_workspace(&root);
    Ok(())
}

#[test]
fn hybrid_ranking_large_top_k_laravel_witness_queries_do_not_panic() -> FriggResult<()> {
    let root = temp_workspace_root("hybrid-large-topk-laravel-witness");
    prepare_workspace(
        &root,
        &[
            ("tests/CreatesApplication.php", "<?php\n"),
            ("tests/DuskTestCase.php", "<?php\n"),
            (
                "resources/views/auth/confirm-password.blade.php",
                "<div>confirm password</div>\n",
            ),
            (
                "resources/views/components/applications/advanced.blade.php",
                "<div>advanced</div>\n",
            ),
            ("app/Livewire/ActivityMonitor.php", "<?php\n"),
            ("app/Livewire/Dashboard.php", "<?php\n"),
        ],
    )?;

    let searcher = TextSearcher::new(FriggConfig::from_workspace_roots(vec![root.clone()])?);
    let output = searcher.search_hybrid_with_filters_using_executor(
            SearchHybridQuery {
                query: "tests fixtures integration creates application dusk case resources views auth confirm auth forgot view components app livewire activity monitor dashboard".to_owned(),
                limit: 200,
                weights: HybridChannelWeights::default(),
                semantic: Some(true),
            },
            SearchFilters::default(),
            &SemanticRuntimeCredentials::default(),
            &PanicSemanticQueryEmbeddingExecutor,
        )?;

    assert_eq!(output.note.semantic_status, HybridSemanticStatus::Disabled);
    assert!(
        !output.matches.is_empty(),
        "large lexical top-k witness queries should still return results instead of panicking"
    );

    cleanup_workspace(&root);
    Ok(())
}

#[test]
fn hybrid_ranking_blends_lexical_graph_and_semantic_channels() -> FriggResult<()> {
    let lexical = vec![
        hybrid_hit("repo-001", "src/a.rs", 10.0, "lex-a"),
        hybrid_hit("repo-001", "src/b.rs", 8.0, "lex-b"),
    ];
    let graph = vec![
        hybrid_hit_with_channel(
            crate::domain::EvidenceChannel::GraphPrecise,
            "repo-001",
            "src/b.rs",
            5.0,
            "graph-b",
        ),
        hybrid_hit_with_channel(
            crate::domain::EvidenceChannel::GraphPrecise,
            "repo-001",
            "src/c.rs",
            4.0,
            "graph-c",
        ),
    ];
    let semantic = vec![
        hybrid_hit_with_channel(
            crate::domain::EvidenceChannel::Semantic,
            "repo-001",
            "src/c.rs",
            0.9,
            "sem-c",
        ),
        hybrid_hit_with_channel(
            crate::domain::EvidenceChannel::Semantic,
            "repo-001",
            "src/a.rs",
            0.2,
            "sem-a",
        ),
    ];

    let ranked = rank_hybrid_evidence(
        &lexical,
        &graph,
        &semantic,
        HybridChannelWeights::default(),
        10,
    )?;
    assert_eq!(ranked.len(), 3);
    assert_eq!(ranked[0].document.path, "src/b.rs");
    assert_eq!(ranked[1].document.path, "src/a.rs");
    assert_eq!(ranked[2].document.path, "src/c.rs");
    assert_eq!(ranked[0].lexical_sources, vec!["lex-b".to_owned()]);
    assert_eq!(ranked[0].graph_sources, vec!["graph-b".to_owned()]);
    assert_eq!(ranked[2].semantic_sources, vec!["sem-c".to_owned()]);

    Ok(())
}

#[test]
fn graph_channel_falls_back_to_exact_stem_candidates_when_lexical_paths_have_no_symbols()
-> FriggResult<()> {
    let root = temp_workspace_root("graph-channel-fallback-exact-stem");
    prepare_workspace(
        &root,
        &[
            (
                "src/Handlers/OrderHandler.php",
                "<?php\n\
                     namespace App\\Handlers;\n\
                     class OrderHandler {\n\
                         public function handle(): void {}\n\
                     }\n",
            ),
            (
                "src/Listeners/OrderListener.php",
                "<?php\n\
                     namespace App\\Listeners;\n\
                     use App\\Handlers\\OrderHandler;\n\
                     class OrderListener {\n\
                         public function handlers(): array {\n\
                             return [[OrderHandler::class, 'handle']];\n\
                         }\n\
                     }\n",
            ),
            (
                "docs/handlers.md",
                "# Handlers\nOrderHandler handle listener overview.\n",
            ),
        ],
    )?;

    let searcher = TextSearcher::new(FriggConfig::from_workspace_roots(vec![root.clone()])?);
    let normalized_filters = normalize_search_filters(SearchFilters::default())?;
    let candidate_universe = searcher.build_candidate_universe(
        &SearchTextQuery {
            query: String::new(),
            path_regex: None,
            limit: 5,
        },
        &normalized_filters,
    );
    let hits = super::graph_channel::search_graph_channel_hits(
        &searcher,
        "OrderHandler handle listener",
        &candidate_universe,
        &[TextMatch {
            match_id: None,
            target_ref: None,
            repository_id: "repo-001".to_owned(),
            path: "docs/handlers.md".to_owned(),
            line: 1,
            column: 1,
            excerpt: "OrderHandler handle listener overview".into(),
            witness_score_hint_millis: None,
        }],
        5,
    )?;

    assert!(
        hits.iter()
            .any(|hit| hit.document.path == "src/Handlers/OrderHandler.php"),
        "graph fallback should recover the handler anchor from exact-stem candidates: {hits:?}"
    );
    assert!(
        hits.iter()
            .any(|hit| hit.document.path == "src/Listeners/OrderListener.php"),
        "graph fallback should emit listener neighbors from php target-evidence edges: {hits:?}"
    );

    cleanup_workspace(&root);
    Ok(())
}

#[test]
fn graph_channel_shares_a_graph_only_for_the_same_files() -> FriggResult<()> {
    const HANDLER: &str = "<?php\nclass OrderHandler {}\n";
    const LINKED: &str = "<?php\nclass OrderListener extends OrderHandler {}\n";
    // As long as the linked version, so only the root or the modification time tells them apart.
    const UNLINKED: &str = "<?php\nclass OrderListener extends OtherHandler {}\n";
    let service = ProjectionStoreService::new();
    let finds_listener_watched = |root: &Path, language: Option<&str>| -> FriggResult<bool> {
        // A searcher per request, as in the server. Both repositories get the id `repo-001`.
        let searcher = TextSearcher::with_runtime_projection_store_service(
            FriggConfig::from_workspace_roots(vec![root.to_path_buf()])?,
            Arc::new(RwLock::new(ValidatedManifestCandidateCache::default())),
            service.clone(),
        );
        let query = SearchTextQuery {
            query: String::new(),
            path_regex: None,
            limit: 5,
        };
        let filters = normalize_search_filters(SearchFilters {
            language: language.map(str::to_owned),
            ..SearchFilters::default()
        })?;
        let universe = searcher.build_candidate_universe(&query, &filters);
        let hits = super::graph_channel::search_graph_channel_hits(
            &searcher,
            "OrderHandler",
            &universe,
            &[],
            5,
        )?;
        assert!(
            hits.iter()
                .any(|hit| hit.document.path == "OrderHandler.php")
        );
        Ok(hits
            .iter()
            .any(|hit| hit.document.path == "OrderListener.php"))
    };
    // Without a watcher a request lists the files.
    let finds_listener = |root: &Path, language: Option<&str>| {
        with_listed_files(root, None, || finds_listener_watched(root, language))
    };

    let linked = temp_workspace_root("hybrid-graph-shared-linked");
    let unlinked = temp_workspace_root("hybrid-graph-shared-unlinked");
    let written = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
    for (root, listener) in [(&linked, LINKED), (&unlinked, UNLINKED)] {
        prepare_workspace(
            root,
            &[
                ("OrderHandler.php", HANDLER),
                ("OrderListener.php", listener),
            ],
        )?;
        for file in ["OrderHandler.php", "OrderListener.php"] {
            fs::File::options()
                .write(true)
                .open(root.join(file))
                .and_then(|file| file.set_modified(written))
                .map_err(FriggError::Io)?;
        }
    }
    let graphs = || service.hybrid_graphs.len();
    assert!(finds_listener(&linked, None)?);
    assert!(finds_listener(&linked, None)?);
    assert_eq!(graphs(), 1, "the second request reuses");
    assert!(
        !finds_listener(&unlinked, None)?,
        "another repository's graph"
    );
    assert!(finds_listener(&linked, None)?);
    assert_eq!(graphs(), 2);

    // Requests with and without a filter use different files, and do not drop each other's graph.
    fs::write(linked.join("order.blade.php"), "<p>Order</p>\n").map_err(FriggError::Io)?;
    assert!(finds_listener(&linked, None)?);
    assert_eq!(graphs(), 2, "the graph without the new file is dropped");
    assert!(finds_listener(&linked, Some("php"))?);
    assert!(finds_listener(&linked, None)?);
    assert_eq!(graphs(), 3);
    fs::write(linked.join("notes.md"), "Order\n").map_err(FriggError::Io)?;
    assert!(finds_listener(&linked, None)?);
    assert_eq!(graphs(), 3, "no graph has this file");
    assert!(finds_listener_watched(&linked, None)?);
    assert_eq!(graphs(), 3, "a request that does not list the files reuses");

    fs::write(linked.join("OrderListener.php"), UNLINKED).map_err(FriggError::Io)?;
    assert!(
        !finds_listener(&linked, None)?,
        "the graph from before the edit"
    );
    assert_eq!(graphs(), 2, "only the new graph and the other repository's");
    assert!(!finds_listener_watched(&linked, Some("php"))?);
    assert!(!finds_listener(&linked, None)?);
    assert_eq!(graphs(), 3, "with a watcher only the watcher drops graphs");

    cleanup_workspace(&linked);
    cleanup_workspace(&unlinked);
    Ok(())
}

#[test]
fn graph_channel_reuses_the_relations_of_a_snapshot() -> FriggResult<()> {
    let root = temp_workspace_root("hybrid-graph-artifact-cache-reuse");
    prepare_workspace(
        &root,
        &[
            (
                "src/Handlers/OrderHandler.php",
                "<?php\n\
                     namespace App\\Handlers;\n\
                     class OrderHandler {\n\
                         public function handle(): void {}\n\
                     }\n",
            ),
            (
                "src/Listeners/OrderListener.php",
                "<?php\n\
                     namespace App\\Listeners;\n\
                     use App\\Handlers\\OrderHandler;\n\
                     class OrderListener {\n\
                         public function handlers(): array {\n\
                             return [[OrderHandler::class, 'handle']];\n\
                         }\n\
                     }\n",
            ),
            (
                "docs/handlers.md",
                "# Handlers\nOrder handler listener overview.\n",
            ),
        ],
    )?;
    let db_path = ensure_provenance_db_parent_dir(&root)?;
    Storage::new(&db_path).initialize()?;
    crate::indexer::index_repository_with_runtime_config(
        "repo-001",
        &root,
        &db_path,
        crate::indexer::IndexMode::Full,
        &SemanticRuntimeConfig::default(),
        &SemanticRuntimeCredentials::default(),
    )?;

    let searcher = TextSearcher::new(FriggConfig::from_workspace_roots(vec![root.clone()])?);
    assert_eq!(searcher.projection_store_service.hybrid_graphs.len(), 0);
    assert_eq!(
        searcher.projection_store_service.path_relation_cache_len(),
        0
    );

    let first = searcher.search_hybrid(SearchHybridQuery {
        query: "OrderHandler handle listener".to_owned(),
        limit: 5,
        weights: HybridChannelWeights::default(),
        semantic: Some(false),
    })?;
    assert!(
        first.matches.iter().any(|entry| {
            entry.document.path == "src/Handlers/OrderHandler.php" && entry.graph_score > 0.0
        }),
        "initial graph query should surface projected graph evidence: {:?}",
        first.matches
    );
    assert_eq!(searcher.projection_store_service.hybrid_graphs.len(), 0);
    assert_eq!(
        searcher.projection_store_service.path_relation_cache_len(),
        1
    );

    let second = searcher.search_hybrid(SearchHybridQuery {
        query: "OrderHandler handle listener".to_owned(),
        limit: 5,
        weights: HybridChannelWeights::default(),
        semantic: Some(false),
    })?;
    assert_eq!(first.matches, second.matches);
    assert_eq!(searcher.projection_store_service.hybrid_graphs.len(), 0);
    assert_eq!(
        searcher.projection_store_service.path_relation_cache_len(),
        1
    );

    cleanup_workspace(&root);
    Ok(())
}

#[test]
fn graph_channel_uses_the_relations_of_a_new_snapshot() -> FriggResult<()> {
    let root = temp_workspace_root("hybrid-graph-artifact-cache-snapshot-change");
    prepare_workspace(
        &root,
        &[
            (
                "src/Handlers/OrderHandler.php",
                "<?php\n\
                     namespace App\\Handlers;\n\
                     class OrderHandler {\n\
                         public function handle(): void {}\n\
                     }\n",
            ),
            (
                "src/Listeners/OrderListener.php",
                "<?php\n\
                     namespace App\\Listeners;\n\
                     use App\\Handlers\\OrderHandler;\n\
                     class OrderListener {\n\
                         public function handlers(): array {\n\
                             return [[OrderHandler::class, 'handle']];\n\
                         }\n\
                     }\n",
            ),
            (
                "docs/handlers.md",
                "# Handlers\nOrder handler listener overview.\n",
            ),
        ],
    )?;
    let db_path = ensure_provenance_db_parent_dir(&root)?;
    Storage::new(&db_path).initialize()?;
    crate::indexer::index_repository_with_runtime_config(
        "repo-001",
        &root,
        &db_path,
        crate::indexer::IndexMode::Full,
        &SemanticRuntimeConfig::default(),
        &SemanticRuntimeCredentials::default(),
    )?;

    let searcher = TextSearcher::new(FriggConfig::from_workspace_roots(vec![root.clone()])?);
    let first = searcher.search_hybrid(SearchHybridQuery {
        query: "OrderHandler handle listener".to_owned(),
        limit: 5,
        weights: HybridChannelWeights::default(),
        semantic: Some(false),
    })?;
    assert!(
        first.matches.iter().any(|entry| {
            entry.document.path == "src/Handlers/OrderHandler.php" && entry.graph_score > 0.0
        }),
        "baseline graph query should surface projected graph evidence: {:?}",
        first.matches
    );
    assert_eq!(searcher.projection_store_service.hybrid_graphs.len(), 0);
    assert_eq!(
        searcher.projection_store_service.path_relation_cache_len(),
        1
    );

    prepare_workspace(
        &root,
        &[
            (
                "src/Handlers/PaymentHandler.php",
                "<?php\n\
                     namespace App\\Handlers;\n\
                     class PaymentHandler {\n\
                         public function handle(): void {}\n\
                     }\n",
            ),
            (
                "src/Listeners/PaymentListener.php",
                "<?php\n\
                     namespace App\\Listeners;\n\
                     use App\\Handlers\\PaymentHandler;\n\
                     class PaymentListener {\n\
                         public function handlers(): array {\n\
                             return [[PaymentHandler::class, 'handle']];\n\
                         }\n\
                     }\n",
            ),
        ],
    )?;
    crate::indexer::index_repository_with_runtime_config(
        "repo-001",
        &root,
        &db_path,
        crate::indexer::IndexMode::Full,
        &SemanticRuntimeConfig::default(),
        &SemanticRuntimeCredentials::default(),
    )?;

    let second = searcher.search_hybrid(SearchHybridQuery {
        query: "PaymentHandler handle listener".to_owned(),
        limit: 5,
        weights: HybridChannelWeights::default(),
        semantic: Some(false),
    })?;
    let payment_graph_hit = second
        .matches
        .iter()
        .find(|entry| entry.document.path.contains("Payment") && entry.graph_score > 0.0)
        .expect("the new snapshot should link the new payment paths");
    assert!(
        payment_graph_hit.graph_score > 0.0,
        "rebuilt graph artifact should contribute graph evidence for new snapshot content: {:?}",
        second.matches
    );
    assert_eq!(searcher.projection_store_service.hybrid_graphs.len(), 0);
    assert_eq!(
        searcher.projection_store_service.path_relation_cache_len(),
        1
    );

    cleanup_workspace(&root);
    Ok(())
}

#[test]
fn hybrid_graph_channel_seeds_from_canonical_runtime_paths_without_exact_symbol_terms()
-> FriggResult<()> {
    let root = temp_workspace_root("hybrid-graph-canonical-path-seed");
    prepare_workspace(
        &root,
        &[
            (
                "src/Handlers/OrderHandler.php",
                "<?php\n\
                     namespace App\\Handlers;\n\
                     class OrderHandler {\n\
                         public function handle(): void {}\n\
                     }\n",
            ),
            (
                "src/Listeners/OrderListener.php",
                "<?php\n\
                     namespace App\\Listeners;\n\
                     use App\\Handlers\\OrderHandler;\n\
                     class OrderListener {\n\
                         public function handlers(): array {\n\
                             return [[OrderHandler::class, 'handle']];\n\
                         }\n\
                     }\n",
            ),
            (
                "docs/handlers.md",
                "# Handlers\nOrder listener wiring overview.\n",
            ),
        ],
    )?;

    let searcher = TextSearcher::new(FriggConfig::from_workspace_roots(vec![root.clone()])?);
    let output = searcher.search_hybrid(SearchHybridQuery {
        query: "order listener wiring".to_owned(),
        limit: 5,
        weights: HybridChannelWeights::default(),
        semantic: Some(false),
    })?;
    let handler = output
        .matches
        .iter()
        .find(|entry| entry.document.path == "src/Handlers/OrderHandler.php")
        .expect("canonical path-seeded graph search should surface the handler runtime file");

    assert!(
        handler.graph_score > 0.0,
        "graph channel should activate from canonical runtime path seeds even without exact symbol terms: {:?}",
        output.matches
    );

    cleanup_workspace(&root);
    Ok(())
}

#[test]
fn hybrid_graph_target_evidence_listener_survives_fusion_and_post_selection() -> FriggResult<()> {
    let root = temp_workspace_root("hybrid-graph-target-evidence-listener");
    prepare_workspace(
        &root,
        &[
            (
                "src/Handlers/OrderHandler.php",
                "<?php\n\
                     namespace App\\Handlers;\n\
                     class OrderHandler {\n\
                         public function handle(): void {}\n\
                     }\n",
            ),
            (
                "src/Listeners/OrderListener.php",
                "<?php\n\
                     namespace App\\Listeners;\n\
                     use App\\Handlers\\OrderHandler;\n\
                     class OrderListener {\n\
                         public function handlers(): array {\n\
                             return [[OrderHandler::class, 'handle']];\n\
                         }\n\
                     }\n",
            ),
            (
                "docs/handlers.md",
                "# Handlers\nOrder handler listener overview.\n",
            ),
        ],
    )?;

    let searcher = TextSearcher::new(FriggConfig::from_workspace_roots(vec![root.clone()])?);
    let output = searcher.search_hybrid(SearchHybridQuery {
        query: "OrderHandler handle listener".to_owned(),
        limit: 5,
        weights: HybridChannelWeights::default(),
        semantic: Some(false),
    })?;

    let ranked_anchor = output
        .ranked_anchors
        .iter()
        .find(|entry| entry.document.path == "src/Listeners/OrderListener.php");
    assert!(
        ranked_anchor.is_some(),
        "listener should survive anchor blending before document grouping: {:?}",
        output.ranked_anchors
    );

    let grouped_pool = output
        .coverage_grouped_pool
        .iter()
        .find(|entry| entry.document.path == "src/Listeners/OrderListener.php");
    assert!(
        grouped_pool.is_some(),
        "listener should survive document grouping before diversification/post-selection: {:?}",
        output.coverage_grouped_pool
    );

    let diversified = super::super::diversify_hybrid_ranked_evidence(
        &output.coverage_grouped_pool,
        5,
        "OrderHandler handle listener",
        &super::super::policy::QueryPathFacts::default(),
    );
    let diversified_listener = diversified
        .iter()
        .find(|entry| entry.document.path == "src/Listeners/OrderListener.php");
    assert!(
        diversified_listener.is_some(),
        "listener should survive diversification before post-selection: {:?}",
        diversified
    );

    let listener = output
        .matches
        .iter()
        .find(|entry| entry.document.path == "src/Listeners/OrderListener.php");
    assert!(
        listener.is_some(),
        "listener should survive final diversification and post-selection: {:?}",
        output.matches
    );

    cleanup_workspace(&root);
    Ok(())
}

#[test]
fn hybrid_ranking_respects_configured_channel_weights() -> FriggResult<()> {
    let lexical = vec![
        hybrid_hit("repo-001", "src/a.rs", 10.0, "lex-a"),
        hybrid_hit("repo-001", "src/b.rs", 8.0, "lex-b"),
    ];
    let graph = vec![
        hybrid_hit_with_channel(
            crate::domain::EvidenceChannel::GraphPrecise,
            "repo-001",
            "src/b.rs",
            5.0,
            "graph-b",
        ),
        hybrid_hit_with_channel(
            crate::domain::EvidenceChannel::GraphPrecise,
            "repo-001",
            "src/c.rs",
            4.0,
            "graph-c",
        ),
    ];
    let semantic = vec![
        hybrid_hit_with_channel(
            crate::domain::EvidenceChannel::Semantic,
            "repo-001",
            "src/c.rs",
            0.9,
            "sem-c",
        ),
        hybrid_hit_with_channel(
            crate::domain::EvidenceChannel::Semantic,
            "repo-001",
            "src/a.rs",
            0.2,
            "sem-a",
        ),
    ];
    let weights = HybridChannelWeights {
        lexical: 0.2,
        graph: 0.2,
        semantic: 0.6,
    };

    let ranked = rank_hybrid_evidence(&lexical, &graph, &semantic, weights, 10)?;
    assert_eq!(ranked.len(), 3);
    assert_eq!(ranked[0].document.path, "src/c.rs");
    assert_eq!(ranked[1].document.path, "src/b.rs");
    assert_eq!(ranked[2].document.path, "src/a.rs");

    Ok(())
}

#[test]
fn hybrid_ranking_is_deterministic_under_tied_scores() -> FriggResult<()> {
    let lexical = vec![
        hybrid_hit("repo-001", "src/b.rs", 1.0, "lex-b"),
        hybrid_hit("repo-001", "src/a.rs", 1.0, "lex-a"),
    ];
    let graph = vec![hybrid_hit_with_channel(
        crate::domain::EvidenceChannel::GraphPrecise,
        "repo-001",
        "src/c.rs",
        1.0,
        "graph-c",
    )];
    let semantic = vec![hybrid_hit_with_channel(
        crate::domain::EvidenceChannel::Semantic,
        "repo-001",
        "src/c.rs",
        1.0,
        "sem-c",
    )];

    let first = rank_hybrid_evidence(
        &lexical,
        &graph,
        &semantic,
        HybridChannelWeights::default(),
        10,
    )?;
    let reversed_lexical = lexical.into_iter().rev().collect::<Vec<_>>();
    let second = rank_hybrid_evidence(
        &reversed_lexical,
        &graph,
        &semantic,
        HybridChannelWeights::default(),
        10,
    )?;

    assert_eq!(first, second);
    assert_eq!(first[0].document.path, "src/a.rs");
    assert_eq!(first[1].document.path, "src/b.rs");
    assert_eq!(first[2].document.path, "src/c.rs");

    Ok(())
}

#[test]
fn hybrid_ranking_semantic_channel_blends_retrieval_when_enabled() -> FriggResult<()> {
    let (searcher, root) =
        semantic_hybrid_fixture("hybrid-semantic-enabled", semantic_runtime_enabled(false))?;
    let credentials = SemanticRuntimeCredentials {
        openai_api_key: Some("test-openai-key".to_owned()),
        gemini_api_key: None,
        openai_compat_api_key: None,
    };
    let semantic_executor = MockSemanticQueryEmbeddingExecutor::success(vec![0.0, 1.0]);

    let output = searcher.search_hybrid_with_filters_using_executor(
        SearchHybridQuery {
            query: "needle".to_owned(),
            limit: 10,
            weights: HybridChannelWeights::default(),
            semantic: Some(true),
        },
        SearchFilters::default(),
        &credentials,
        &semantic_executor,
    )?;

    assert_eq!(output.note.semantic_status, HybridSemanticStatus::Ok);
    assert!(output.note.semantic_hit_count > 0);
    assert!(output.note.semantic_match_count > 0);
    assert!(output.note.semantic_enabled);
    assert!(output.note.semantic_reason.is_none());
    assert!(
        output.matches.len() >= 2,
        "expected at least two hybrid matches from lexical + semantic fixture"
    );
    assert_eq!(
        output.matches[0].document.path, "src/z.rs",
        "semantic similarity should promote src/z.rs above lexical tie ordering"
    );
    assert!(
        output.matches[0].semantic_score > output.matches[1].semantic_score,
        "top-ranked semantic score should be strictly greater for promoted path"
    );
    assert!(
        output.matches[0]
            .semantic_sources
            .iter()
            .any(|source| source.starts_with("chunk-src_z.rs")),
        "semantic sources should include deterministic chunk provenance ids"
    );
    let semantic_match = output
        .matches
        .iter()
        .find(|matched| matched.document.path == "src/z.rs")
        .expect("semantic-promoted match should be present");
    assert_eq!(semantic_match.document.line, 2);
    assert_eq!(semantic_match.anchor.start_line, 2);
    assert_eq!(semantic_match.anchor.end_line, 2);
    let semantic_channel = output
        .channel_results
        .iter()
        .find(|result| result.channel == crate::domain::EvidenceChannel::Semantic)
        .expect("semantic channel result should be present");
    let semantic_hit = semantic_channel
        .hits
        .iter()
        .find(|hit| hit.document.path == "src/z.rs")
        .expect("semantic hit for src/z.rs should be present");
    assert_eq!(semantic_hit.anchor.start_line, 2);
    assert_eq!(semantic_hit.anchor.end_line, 3);

    cleanup_workspace(&root);
    Ok(())
}

#[test]
fn hybrid_ranking_semantic_channel_ignores_excluded_paths_and_non_active_models() -> FriggResult<()>
{
    let root = temp_workspace_root("hybrid-semantic-filtered");
    prepare_workspace(
        &root,
        &[
            ("src/current.rs", "pub fn current() {}\n"),
            ("src/legacy.rs", "pub fn legacy() {}\n"),
            ("target/debug/app.rs", "pub fn target_artifact() {}\n"),
        ],
    )?;
    let mut legacy = semantic_record(
        "repo-001",
        "snapshot-001",
        "src/legacy.rs",
        0,
        vec![1.0, 0.0],
    );
    legacy.provider = "google".to_owned();
    legacy.model = "gemini-embedding-001".to_owned();
    let target = semantic_record(
        "repo-001",
        "snapshot-001",
        "target/debug/app.rs",
        0,
        vec![1.0, 0.0],
    );
    seed_semantic_embeddings(
        &root,
        "repo-001",
        "snapshot-001",
        &[
            semantic_record(
                "repo-001",
                "snapshot-001",
                "src/current.rs",
                0,
                vec![1.0, 0.0],
            ),
            legacy,
            target,
        ],
    )?;

    let mut config = FriggConfig::from_workspace_roots(vec![root.clone()])?;
    config.semantic_runtime = semantic_runtime_enabled(false);
    let searcher = TextSearcher::new(config);
    let output = searcher.search_hybrid_with_filters_using_executor(
        SearchHybridQuery {
            query: "current symbol".to_owned(),
            limit: 10,
            weights: HybridChannelWeights::default(),
            semantic: Some(true),
        },
        SearchFilters::default(),
        &SemanticRuntimeCredentials {
            openai_api_key: Some("test-openai-key".to_owned()),
            gemini_api_key: Some("test-gemini-key".to_owned()),
            openai_compat_api_key: None,
        },
        &MockSemanticQueryEmbeddingExecutor::success(vec![1.0, 0.0]),
    )?;

    let paths = output
        .matches
        .iter()
        .map(|entry| entry.document.path.as_str())
        .collect::<Vec<_>>();
    assert!(
        paths.contains(&"src/current.rs"),
        "active-model semantic path should remain visible: {paths:?}"
    );
    assert!(
        !paths.contains(&"src/legacy.rs"),
        "rows for other provider/model combinations must be ignored: {paths:?}"
    );
    assert!(
        !paths.iter().any(|path| path.starts_with("target/")),
        "excluded runtime paths must not surface from semantic storage: {paths:?}"
    );

    cleanup_workspace(&root);
    Ok(())
}

#[test]
fn hybrid_ranking_semantic_local_provider_uses_local_model_partition_and_short_vector_projection()
-> FriggResult<()> {
    let root = temp_workspace_root("hybrid-semantic-local-partition-short-vector");
    prepare_workspace(
        &root,
        &[
            (
                "src/local.rs",
                "pub fn local_semantic_match() { let _ = \"needle\"; }\n",
            ),
            (
                "src/openai.rs",
                "pub fn openai_semantic_partition() { let _ = \"needle\"; }\n",
            ),
        ],
    )?;

    let mut local = semantic_record(
        "repo-001",
        "snapshot-001",
        "src/local.rs",
        0,
        vec![1.0, 0.0],
    );
    local.provider = "local".to_owned();
    local.model = "all-MiniLM-L6-v2".to_owned();
    local.embedding = vec![1.0, 0.0];

    let mut openai = semantic_record(
        "repo-001",
        "snapshot-001",
        "src/openai.rs",
        0,
        vec![1.0, 0.0],
    );
    openai.provider = "openai".to_owned();
    openai.model = "text-embedding-3-small".to_owned();

    seed_semantic_embeddings(&root, "repo-001", "snapshot-001", &[local, openai])?;

    let mut config = FriggConfig::from_workspace_roots(vec![root.clone()])?;
    config.semantic_runtime = semantic_runtime_enabled_local(false);
    let searcher = TextSearcher::new(config);
    let output = searcher.search_hybrid_with_filters_using_executor(
        SearchHybridQuery {
            query: "needle local semantic".to_owned(),
            limit: 10,
            weights: HybridChannelWeights::default(),
            semantic: Some(true),
        },
        SearchFilters::default(),
        &SemanticRuntimeCredentials::default(),
        &MockSemanticQueryEmbeddingExecutor::success_unpadded(vec![1.0, 0.0]),
    )?;
    let paths = output
        .matches
        .iter()
        .map(|entry| entry.document.path.as_str())
        .collect::<Vec<_>>();

    assert_eq!(output.note.semantic_status, HybridSemanticStatus::Ok);
    assert!(paths.contains(&"src/local.rs"));
    assert!(
        !output
            .matches
            .iter()
            .any(|entry| entry.document.path == "src/openai.rs" && entry.semantic_score > 0.0),
        "semantic retrieval must ignore rows outside the active local provider/model partition"
    );

    cleanup_workspace(&root);
    Ok(())
}

#[test]
fn hybrid_ranking_semantic_local_provider_failure_degrades_non_strict() -> FriggResult<()> {
    let (searcher, root) = semantic_hybrid_fixture(
        "hybrid-semantic-local-missing-non-strict",
        semantic_runtime_enabled_local(false),
    )?;
    let semantic_executor =
        MockSemanticQueryEmbeddingExecutor::failure("local_model_corrupt: no complete snapshot");

    let output = searcher.search_hybrid_with_filters_using_executor(
        SearchHybridQuery {
            query: "needle".to_owned(),
            limit: 10,
            weights: HybridChannelWeights::default(),
            semantic: Some(true),
        },
        SearchFilters::default(),
        &SemanticRuntimeCredentials::default(),
        &semantic_executor,
    )?;

    assert_eq!(output.note.semantic_status, HybridSemanticStatus::Degraded);
    assert!(!output.note.semantic_enabled);
    assert!(
        output
            .note
            .semantic_reason
            .as_deref()
            .is_some_and(|reason| reason.contains("local_model_corrupt")),
        "non-strict local provider failure degradation should include provider failure detail"
    );

    cleanup_workspace(&root);
    Ok(())
}

#[test]
fn hybrid_ranking_semantic_local_provider_failure_fails_strict() -> FriggResult<()> {
    let (searcher, root) = semantic_hybrid_fixture(
        "hybrid-semantic-local-missing-strict",
        semantic_runtime_enabled_local(true),
    )?;
    let semantic_executor =
        MockSemanticQueryEmbeddingExecutor::failure("local_model_corrupt: no complete snapshot");

    let error = searcher
        .search_hybrid_with_filters_using_executor(
            SearchHybridQuery {
                query: "needle".to_owned(),
                limit: 10,
                weights: HybridChannelWeights::default(),
                semantic: Some(true),
            },
            SearchFilters::default(),
            &SemanticRuntimeCredentials::default(),
            &semantic_executor,
        )
        .expect_err("strict local semantic failures should abort the hybrid query");
    let message = error.to_string();
    assert!(message.contains("semantic_status=strict_failure"));
    assert!(message.contains("local_model_corrupt"));

    cleanup_workspace(&root);
    Ok(())
}

#[test]
fn hybrid_ranking_semantic_channel_can_be_disabled_per_query_toggle() -> FriggResult<()> {
    let (searcher, root) = semantic_hybrid_fixture(
        "hybrid-semantic-toggle-off",
        semantic_runtime_enabled(false),
    )?;
    let credentials = SemanticRuntimeCredentials {
        openai_api_key: Some("test-openai-key".to_owned()),
        gemini_api_key: None,
        openai_compat_api_key: None,
    };
    let semantic_executor = PanicSemanticQueryEmbeddingExecutor;

    let output = searcher.search_hybrid_with_filters_using_executor(
        SearchHybridQuery {
            query: "needle".to_owned(),
            limit: 10,
            weights: HybridChannelWeights::default(),
            semantic: Some(false),
        },
        SearchFilters::default(),
        &credentials,
        &semantic_executor,
    )?;

    assert_eq!(output.note.semantic_status, HybridSemanticStatus::Disabled);
    assert_eq!(output.note.semantic_hit_count, 0);
    assert_eq!(output.note.semantic_match_count, 0);
    assert!(!output.note.semantic_enabled);
    assert_eq!(
        output.note.semantic_reason.as_deref(),
        Some("semantic channel disabled by request toggle")
    );
    assert!(
        output
            .matches
            .iter()
            .all(|evidence| evidence.semantic_score == 0.0),
        "semantic channel scores should be zero when semantic toggle is disabled"
    );

    cleanup_workspace(&root);
    Ok(())
}

#[test]
fn hybrid_ranking_semantic_channel_degrades_on_provider_failure_non_strict() -> FriggResult<()> {
    let (searcher, root) =
        semantic_hybrid_fixture("hybrid-semantic-degraded", semantic_runtime_enabled(false))?;
    let credentials = SemanticRuntimeCredentials {
        openai_api_key: Some("test-openai-key".to_owned()),
        gemini_api_key: None,
        openai_compat_api_key: None,
    };
    let semantic_executor =
        MockSemanticQueryEmbeddingExecutor::failure("mock semantic provider unavailable");

    let output = searcher.search_hybrid_with_filters_using_executor(
        SearchHybridQuery {
            query: "needle".to_owned(),
            limit: 10,
            weights: HybridChannelWeights::default(),
            semantic: Some(true),
        },
        SearchFilters::default(),
        &credentials,
        &semantic_executor,
    )?;

    assert_eq!(output.note.semantic_status, HybridSemanticStatus::Degraded);
    assert_eq!(output.note.semantic_hit_count, 0);
    assert_eq!(output.note.semantic_match_count, 0);
    assert!(!output.note.semantic_enabled);
    assert!(
        output
            .note
            .semantic_reason
            .as_deref()
            .is_some_and(|reason| reason.contains("mock semantic provider unavailable")),
        "degraded note should include deterministic provider failure reason"
    );
    assert!(
        output
            .matches
            .iter()
            .all(|entry| entry.semantic_score == 0.0),
        "semantic scores should be zero when semantic channel degrades"
    );

    cleanup_workspace(&root);
    Ok(())
}

#[test]
fn hybrid_ranking_semantic_channel_strict_mode_surfaces_strict_failure() -> FriggResult<()> {
    let (searcher, root) = semantic_hybrid_fixture(
        "hybrid-semantic-strict-failure",
        semantic_runtime_enabled(true),
    )?;
    let credentials = SemanticRuntimeCredentials {
        openai_api_key: Some("test-openai-key".to_owned()),
        gemini_api_key: None,
        openai_compat_api_key: None,
    };
    let semantic_executor =
        MockSemanticQueryEmbeddingExecutor::failure("mock semantic provider unavailable");

    let err = searcher
        .search_hybrid_with_filters_using_executor(
            SearchHybridQuery {
                query: "needle".to_owned(),
                limit: 10,
                weights: HybridChannelWeights::default(),
                semantic: Some(true),
            },
            SearchFilters::default(),
            &credentials,
            &semantic_executor,
        )
        .expect_err("strict semantic mode should fail on semantic provider errors");
    let err_message = err.to_string();
    assert!(
        err_message.contains("semantic_status=strict_failure"),
        "strict mode failure should carry deterministic strict status metadata: {err_message}"
    );
    assert!(
        err_message.contains("mock semantic provider unavailable"),
        "strict mode failure should include semantic channel failure reason: {err_message}"
    );

    cleanup_workspace(&root);
    Ok(())
}

#[test]
fn hybrid_ranking_semantic_enabled_replay_is_deterministic() -> FriggResult<()> {
    let (searcher, root) = semantic_hybrid_fixture(
        "hybrid-semantic-enabled-deterministic-replay",
        semantic_runtime_enabled(false),
    )?;
    let credentials = SemanticRuntimeCredentials {
        openai_api_key: Some("test-openai-key".to_owned()),
        gemini_api_key: None,
        openai_compat_api_key: None,
    };
    let semantic_executor = MockSemanticQueryEmbeddingExecutor::success(vec![0.0, 1.0]);

    let first = searcher.search_hybrid_with_filters_using_executor(
        SearchHybridQuery {
            query: "needle".to_owned(),
            limit: 10,
            weights: HybridChannelWeights::default(),
            semantic: Some(true),
        },
        SearchFilters::default(),
        &credentials,
        &semantic_executor,
    )?;
    let second = searcher.search_hybrid_with_filters_using_executor(
        SearchHybridQuery {
            query: "needle".to_owned(),
            limit: 10,
            weights: HybridChannelWeights::default(),
            semantic: Some(true),
        },
        SearchFilters::default(),
        &credentials,
        &semantic_executor,
    )?;

    assert_eq!(first.matches, second.matches);
    assert_eq!(first.note, second.note);
    assert_eq!(first.diagnostics, second.diagnostics);
    assert_eq!(first.note.semantic_status, HybridSemanticStatus::Ok);

    cleanup_workspace(&root);
    Ok(())
}

#[test]
fn hybrid_ranking_semantic_degraded_replay_is_deterministic() -> FriggResult<()> {
    let (searcher, root) = semantic_hybrid_fixture(
        "hybrid-semantic-degraded-deterministic-replay",
        semantic_runtime_enabled(false),
    )?;
    let credentials = SemanticRuntimeCredentials {
        openai_api_key: Some("test-openai-key".to_owned()),
        gemini_api_key: None,
        openai_compat_api_key: None,
    };
    let semantic_executor =
        MockSemanticQueryEmbeddingExecutor::failure("mock semantic provider unavailable");

    let first = searcher.search_hybrid_with_filters_using_executor(
        SearchHybridQuery {
            query: "needle".to_owned(),
            limit: 10,
            weights: HybridChannelWeights::default(),
            semantic: Some(true),
        },
        SearchFilters::default(),
        &credentials,
        &semantic_executor,
    )?;
    let second = searcher.search_hybrid_with_filters_using_executor(
        SearchHybridQuery {
            query: "needle".to_owned(),
            limit: 10,
            weights: HybridChannelWeights::default(),
            semantic: Some(true),
        },
        SearchFilters::default(),
        &credentials,
        &semantic_executor,
    )?;

    assert_eq!(first.matches, second.matches);
    assert_eq!(first.note, second.note);
    assert_eq!(first.diagnostics, second.diagnostics);
    assert_eq!(first.note.semantic_status, HybridSemanticStatus::Degraded);

    cleanup_workspace(&root);
    Ok(())
}

#[test]
fn hybrid_ranking_semantic_strict_failure_replay_is_deterministic() -> FriggResult<()> {
    let (searcher, root) = semantic_hybrid_fixture(
        "hybrid-semantic-strict-deterministic-replay",
        semantic_runtime_enabled(true),
    )?;
    let credentials = SemanticRuntimeCredentials {
        openai_api_key: Some("test-openai-key".to_owned()),
        gemini_api_key: None,
        openai_compat_api_key: None,
    };
    let semantic_executor =
        MockSemanticQueryEmbeddingExecutor::failure("mock semantic provider unavailable");

    let first = searcher
        .search_hybrid_with_filters_using_executor(
            SearchHybridQuery {
                query: "needle".to_owned(),
                limit: 10,
                weights: HybridChannelWeights::default(),
                semantic: Some(true),
            },
            SearchFilters::default(),
            &credentials,
            &semantic_executor,
        )
        .expect_err("strict semantic mode should fail deterministically");
    let second = searcher
        .search_hybrid_with_filters_using_executor(
            SearchHybridQuery {
                query: "needle".to_owned(),
                limit: 10,
                weights: HybridChannelWeights::default(),
                semantic: Some(true),
            },
            SearchFilters::default(),
            &credentials,
            &semantic_executor,
        )
        .expect_err("strict semantic mode should fail deterministically");

    assert_eq!(first.to_string(), second.to_string());
    assert!(first.to_string().contains("semantic_status=strict_failure"));

    cleanup_workspace(&root);
    Ok(())
}

#[test]
fn hybrid_search_semantic_query_embedding_works_inside_existing_tokio_runtime() -> FriggResult<()> {
    let (searcher, root) = semantic_hybrid_fixture(
        "hybrid-semantic-inside-current-runtime",
        semantic_runtime_enabled(false),
    )?;
    let credentials = SemanticRuntimeCredentials {
        openai_api_key: Some("test-openai-key".to_owned()),
        gemini_api_key: None,
        openai_compat_api_key: None,
    };
    let semantic_executor = MockSemanticQueryEmbeddingExecutor::success(vec![1.0, 0.0]);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("test runtime should build");

    let output = runtime.block_on(async {
        searcher.search_hybrid_with_filters_using_executor(
            SearchHybridQuery {
                query: "needle".to_owned(),
                limit: 10,
                weights: HybridChannelWeights::default(),
                semantic: Some(true),
            },
            SearchFilters::default(),
            &credentials,
            &semantic_executor,
        )
    })?;

    assert!(
        !output.matches.is_empty(),
        "hybrid search inside an existing runtime should still return matches"
    );
    assert_eq!(output.note.semantic_status, HybridSemanticStatus::Ok);

    cleanup_workspace(&root);
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hybrid_search_cancels_an_inflight_semantic_query_embedding() {
    let cancellation = Arc::new(AtomicBool::new(false));
    let worker_cancellation = Arc::clone(&cancellation);
    let worker = tokio::task::spawn_blocking(move || {
        crate::mcp::with_search_work_cancellation(Some(worker_cancellation), || {
            crate::searcher::semantic::block_on_semantic_query_embedding(
                &PendingSemanticQueryEmbeddingExecutor,
                SemanticRuntimeProvider::OpenAi,
                "text-embedding-3-small",
                "semantic query".to_owned(),
            )
        })
    });

    tokio::time::sleep(Duration::from_millis(50)).await;
    cancellation.store(true, Ordering::Relaxed);
    let error = tokio::time::timeout(Duration::from_secs(1), worker)
        .await
        .expect("cancelled semantic query should stop promptly")
        .expect("semantic query worker should join")
        .expect_err("cancelled semantic query should return an error");
    assert!(error.to_string().contains("cancelled"));
}
