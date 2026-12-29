//! Regression tests for semantic chunking, embedding persistence across index, and runtime executor integration.

use super::manifest::assert_changed_run_equals_new_index;
use super::support::*;

#[test]
fn semantic_indexing_index_persists_deterministic_embeddings_when_enabled() -> FriggResult<()> {
    let db_path = temp_db_path("semantic-enabled-roundtrip");
    let workspace_root = temp_workspace_root("semantic-enabled-roundtrip");
    prepare_workspace(
        &workspace_root,
        &[
            ("src/main.rs", "pub fn main_api() { println!(\"main\"); }\n"),
            (
                "src/lib.rs",
                "pub struct User;\nimpl User { pub fn id(&self) -> u64 { 7 } }\n",
            ),
            ("README.md", "# Frigg\nsemantic runtime indexed\n"),
        ],
    )?;

    let semantic_runtime = semantic_runtime_enabled_openai();
    let credentials = SemanticRuntimeCredentials {
        openai_api_key: Some("test-openai-key".to_owned()),
        gemini_api_key: None,
        openai_compat_api_key: None,
    };
    let executor = FixtureSemanticEmbeddingExecutor;
    let first = index_repository_with_semantic_executor(
        "repo-001",
        &workspace_root,
        &db_path,
        IndexMode::Full,
        &semantic_runtime,
        &credentials,
        &executor,
    )?;
    let storage = Storage::new(&db_path);
    let first_semantic =
        storage.load_semantic_embeddings_for_repository_snapshot("repo-001", &first.snapshot_id)?;
    assert!(
        !first_semantic.is_empty(),
        "expected semantic embeddings for supported source and markdown files"
    );
    assert!(
        first_semantic
            .iter()
            .all(|record| record.path.starts_with("src/") || record.path == "README.md"),
        "semantic indexing should use repository-relative canonical source paths"
    );
    assert!(
        first_semantic
            .iter()
            .any(|record| record.path == "README.md"),
        "README.md should participate in semantic indexing"
    );
    assert!(
        first_semantic
            .windows(2)
            .all(|window| window[0].path <= window[1].path),
        "semantic records should be deterministically ordered by path"
    );

    let second = index_repository_with_semantic_executor(
        "repo-001",
        &workspace_root,
        &db_path,
        IndexMode::Full,
        &semantic_runtime,
        &credentials,
        &executor,
    )?;
    let second_semantic = storage
        .load_semantic_embeddings_for_repository_snapshot("repo-001", &second.snapshot_id)?;
    assert_eq!(first.snapshot_id, second.snapshot_id);
    assert_eq!(first_semantic, second_semantic);

    cleanup_workspace(&workspace_root);
    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn semantic_indexing_emits_batched_file_progress() -> FriggResult<()> {
    let db_path = temp_db_path("semantic-file-progress");
    let workspace_root = temp_workspace_root("semantic-file-progress");
    let first_file = format!(
        "{}\n",
        "x".repeat(SEMANTIC_CHUNK_MAX_CHARS.saturating_sub(1))
    )
    .repeat(24);
    prepare_workspace(
        &workspace_root,
        &[
            ("src/first.rs", first_file.as_str()),
            ("src/second.rs", "pub fn second() {}\n"),
        ],
    )?;

    let events = Mutex::new(Vec::new());
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("test runtime should build");
    runtime.block_on(async {
        index_repository_with_semantic_executor_and_progress(
            "repo-001",
            &workspace_root,
            &db_path,
            IndexMode::Full,
            &semantic_runtime_enabled_openai(),
            &SemanticRuntimeCredentials {
                openai_api_key: Some("test-openai-key".to_owned()),
                gemini_api_key: None,
                openai_compat_api_key: None,
            },
            &FixtureSemanticEmbeddingExecutor,
            |event| {
                events
                    .lock()
                    .expect("semantic progress events lock should not be poisoned")
                    .push(event);
            },
        )
    })?;

    let progress = events
        .into_inner()
        .expect("semantic progress events lock should not be poisoned")
        .into_iter()
        .filter_map(|event| Some((event.semantic_files_completed?, event.semantic_files_total?)))
        .collect::<Vec<_>>();
    assert_eq!(progress, vec![(0, 2), (1, 2), (2, 2)]);

    cleanup_workspace(&workspace_root);
    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn semantic_indexing_local_provider_persists_local_model_rows_and_projects_short_vectors()
-> FriggResult<()> {
    let db_path = temp_db_path("semantic-local-provider-short-vector");
    let workspace_root = temp_workspace_root("semantic-local-provider-short-vector");
    prepare_workspace(
        &workspace_root,
        &[("src/local.rs", "pub fn local_semantic_index() {}\n")],
    )?;

    let semantic_runtime = semantic_runtime_enabled_local();
    let summary = index_repository_with_semantic_executor(
        "repo-001",
        &workspace_root,
        &db_path,
        IndexMode::Full,
        &semantic_runtime,
        &SemanticRuntimeCredentials::default(),
        &ShortSemanticEmbeddingExecutor,
    )?;

    let storage = Storage::new(&db_path);
    let semantic_rows = storage
        .load_semantic_embeddings_for_repository_snapshot("repo-001", &summary.snapshot_id)?;
    assert!(!semantic_rows.is_empty());
    assert!(semantic_rows.iter().all(|record| {
        record.provider == "local"
            && record.model == "all-MiniLM-L6-v2"
            && record.embedding.len() == 2
    }));

    let health =
        storage.audit_semantic_embedding_partition("repo-001", "local", "all-MiniLM-L6-v2")?;
    assert!(health.embeddings_valid);
    assert_eq!(
        health.covered_snapshot_id.as_deref(),
        Some(summary.snapshot_id.as_str())
    );

    cleanup_workspace(&workspace_root);
    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn semantic_indexing_local_model_alias_indexes_with_canonical_partition() -> FriggResult<()> {
    let db_path = temp_db_path("semantic-local-model-alias");
    let workspace_root = temp_workspace_root("semantic-local-model-alias");
    prepare_workspace(
        &workspace_root,
        &[("src/alias.rs", "pub fn local_model_alias_index() {}\n")],
    )?;

    let semantic_runtime = SemanticRuntimeConfig {
        enabled: true,
        provider: Some(SemanticRuntimeProvider::Local),
        model: Some("AllMiniLML6V2".to_owned()),
        strict_mode: false,
        openai_compat_endpoint: None,
    };
    let summary = index_repository_with_semantic_executor(
        "repo-001",
        &workspace_root,
        &db_path,
        IndexMode::Full,
        &semantic_runtime,
        &SemanticRuntimeCredentials::default(),
        &ShortSemanticEmbeddingExecutor,
    )?;

    assert_eq!(summary.semantic_model.as_deref(), Some("all-MiniLM-L6-v2"));

    let storage = Storage::new(&db_path);
    let semantic_rows = storage
        .load_semantic_embeddings_for_repository_snapshot("repo-001", &summary.snapshot_id)?;
    assert!(!semantic_rows.is_empty());
    assert!(
        semantic_rows
            .iter()
            .all(|record| { record.provider == "local" && record.model == "all-MiniLM-L6-v2" })
    );

    cleanup_workspace(&workspace_root);
    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn semantic_full_index_skips_stale_deleted_absolute_paths_outside_workspace() -> FriggResult<()> {
    let db_path = temp_db_path("semantic-full-stale-deleted-outside-root");
    let workspace_root = temp_workspace_root("semantic-full-stale-deleted-outside-root");
    prepare_workspace(
        &workspace_root,
        &[
            ("AGENTS.md", "# Workspace instructions\n"),
            ("src/lib.rs", "pub fn current_workspace() {}\n"),
        ],
    )?;

    let stale_root = temp_workspace_root("semantic-full-stale-old-root");
    let stale_agents_path = stale_root.join("AGENTS.md");
    assert!(
        !stale_agents_path.exists(),
        "stale manifest path must not exist: {}",
        stale_agents_path.display()
    );

    let manifest_store = ManifestStore::new(&db_path);
    manifest_store.initialize()?;
    manifest_store.persist_snapshot_manifest(
        "repo-001",
        "snapshot-stale-root",
        &[FileDigest {
            path: stale_agents_path,
            size_bytes: 21,
            mtime_ns: Some(1),
            hash_blake3_hex: "stale-agents-hash".to_owned(),
        }],
    )?;

    let semantic_runtime = semantic_runtime_enabled_openai();
    let credentials = SemanticRuntimeCredentials {
        openai_api_key: Some("test-openai-key".to_owned()),
        gemini_api_key: None,
        openai_compat_api_key: None,
    };
    let summary = index_repository_with_semantic_executor(
        "repo-001",
        &workspace_root,
        &db_path,
        IndexMode::Full,
        &semantic_runtime,
        &credentials,
        &FixtureSemanticEmbeddingExecutor,
    )?;

    assert_eq!(summary.deleted_paths, Vec::<String>::new());
    assert_eq!(
        summary.changed_paths,
        vec!["AGENTS.md".to_owned(), "src/lib.rs".to_owned()]
    );

    let storage = Storage::new(&db_path);
    let semantic_rows = storage
        .load_semantic_embeddings_for_repository_snapshot("repo-001", &summary.snapshot_id)?;
    assert!(
        semantic_rows
            .iter()
            .any(|record| record.path == "AGENTS.md"),
        "current AGENTS.md should be indexed after skipping the stale deleted path"
    );
    assert!(
        semantic_rows
            .iter()
            .all(|record| !record.path.contains("semantic-full-stale-old-root")),
        "stale absolute paths must not leak into semantic records"
    );

    cleanup_workspace(&workspace_root);
    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn semantic_changed_only_full_rebuilds_when_deleted_path_cannot_be_mapped() -> FriggResult<()> {
    let db_path = temp_db_path("semantic-changed-stale-deleted-outside-root");
    let old_workspace_root = temp_workspace_root("semantic-changed-stale-old-root");
    prepare_workspace(
        &old_workspace_root,
        &[("legacy.rs", "pub fn legacy_workspace() {}\n")],
    )?;

    let semantic_runtime = semantic_runtime_enabled_openai();
    let credentials = SemanticRuntimeCredentials {
        openai_api_key: Some("test-openai-key".to_owned()),
        gemini_api_key: None,
        openai_compat_api_key: None,
    };
    let old_summary = index_repository_with_semantic_executor(
        "repo-001",
        &old_workspace_root,
        &db_path,
        IndexMode::Full,
        &semantic_runtime,
        &credentials,
        &FixtureSemanticEmbeddingExecutor,
    )?;
    let storage = Storage::new(&db_path);
    let old_semantic_rows = storage
        .load_semantic_embeddings_for_repository_snapshot("repo-001", &old_summary.snapshot_id)?;
    assert!(
        old_semantic_rows
            .iter()
            .any(|record| record.path == "legacy.rs"),
        "old semantic snapshot should contain the legacy path before simulating a moved workspace"
    );
    cleanup_workspace(&old_workspace_root);

    let new_workspace_root = temp_workspace_root("semantic-changed-stale-new-root");
    prepare_workspace(
        &new_workspace_root,
        &[("src/lib.rs", "pub fn current_workspace() {}\n")],
    )?;

    let plan = build_index_plan_for_tests(
        "repo-001",
        &new_workspace_root,
        &db_path,
        IndexMode::ChangedOnly,
        &semantic_runtime,
        &[],
    )?;
    assert_eq!(
        plan.semantic_refresh.mode,
        SemanticRefreshMode::FullRebuildFromChangedOnly
    );
    assert!(plan.semantic_refresh.deleted_paths.is_empty());

    let new_summary = index_repository_with_semantic_executor(
        "repo-001",
        &new_workspace_root,
        &db_path,
        IndexMode::ChangedOnly,
        &semantic_runtime,
        &credentials,
        &FixtureSemanticEmbeddingExecutor,
    )?;

    assert_eq!(new_summary.files_deleted, 1);
    assert!(new_summary.deleted_paths.is_empty());
    let new_semantic_rows = storage
        .load_semantic_embeddings_for_repository_snapshot("repo-001", &new_summary.snapshot_id)?;
    assert!(
        new_semantic_rows
            .iter()
            .any(|record| record.path == "src/lib.rs"),
        "new semantic snapshot should contain the current workspace path"
    );
    assert!(
        new_semantic_rows
            .iter()
            .all(|record| record.path != "legacy.rs"),
        "unmappable stale deleted paths should force a full rebuild instead of carrying old semantic rows forward"
    );

    cleanup_workspace(&new_workspace_root);
    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn semantic_indexing_enabled_succeeds_inside_existing_tokio_runtime() -> FriggResult<()> {
    let db_path = temp_db_path("semantic-enabled-inside-runtime");
    let workspace_root = temp_workspace_root("semantic-enabled-inside-runtime");
    prepare_workspace(
        &workspace_root,
        &[("src/main.rs", "pub fn inside_runtime() {}\n")],
    )?;

    let semantic_runtime = semantic_runtime_enabled_openai();
    let credentials = SemanticRuntimeCredentials {
        openai_api_key: Some("test-openai-key".to_owned()),
        gemini_api_key: None,
        openai_compat_api_key: None,
    };
    let executor = FixtureSemanticEmbeddingExecutor;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("test runtime should build");
    let summary = runtime.block_on(async {
        index_repository_with_semantic_executor(
            "repo-001",
            &workspace_root,
            &db_path,
            IndexMode::Full,
            &semantic_runtime,
            &credentials,
            &executor,
        )
    })?;

    let storage = Storage::new(&db_path);
    let semantic_rows = storage
        .load_semantic_embeddings_for_repository_snapshot("repo-001", &summary.snapshot_id)?;
    assert!(
        !semantic_rows.is_empty(),
        "expected semantic embeddings when index runs inside a tokio runtime"
    );

    cleanup_workspace(&workspace_root);
    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn semantic_indexing_disabled_preserves_index_behavior() -> FriggResult<()> {
    let db_path = temp_db_path("semantic-disabled-preserves");
    let workspace_root = temp_workspace_root("semantic-disabled-preserves");
    prepare_workspace(
        &workspace_root,
        &[("src/main.rs", "fn main() {}\n"), ("README.md", "hello\n")],
    )?;

    let summary = index_repository_with_semantic_executor(
        "repo-001",
        &workspace_root,
        &db_path,
        IndexMode::Full,
        &SemanticRuntimeConfig::default(),
        &SemanticRuntimeCredentials::default(),
        &RuntimeSemanticEmbeddingExecutor::with_endpoint(
            SemanticRuntimeCredentials::default(),
            None,
        ),
    )?;
    assert_eq!(summary.files_scanned, 2);
    assert_eq!(summary.files_changed, 2);
    assert_eq!(summary.files_deleted, 0);

    let storage = Storage::new(&db_path);
    let semantic_rows = storage
        .load_semantic_embeddings_for_repository_snapshot("repo-001", &summary.snapshot_id)?;
    assert!(semantic_rows.is_empty());

    cleanup_workspace(&workspace_root);
    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn semantic_indexing_validation_failure_keeps_existing_semantic_state() -> FriggResult<()> {
    let db_path = temp_db_path("semantic-invalid-does-not-mutate");
    let workspace_root = temp_workspace_root("semantic-invalid-does-not-mutate");
    prepare_workspace(
        &workspace_root,
        &[
            ("src/main.rs", "pub fn stable() {}\n"),
            ("README.md", "hello\n"),
        ],
    )?;

    let executor = FixtureSemanticEmbeddingExecutor;
    let valid_runtime = semantic_runtime_enabled_openai();
    let valid_credentials = SemanticRuntimeCredentials {
        openai_api_key: Some("test-openai-key".to_owned()),
        gemini_api_key: None,
        openai_compat_api_key: None,
    };
    let valid_summary = index_repository_with_semantic_executor(
        "repo-001",
        &workspace_root,
        &db_path,
        IndexMode::Full,
        &valid_runtime,
        &valid_credentials,
        &executor,
    )?;

    let storage = Storage::new(&db_path);
    let before = storage
        .load_semantic_embeddings_for_repository_snapshot("repo-001", &valid_summary.snapshot_id)?;
    assert!(
        !before.is_empty(),
        "expected seeded semantic records before invalid index attempt"
    );

    let invalid_runtime = SemanticRuntimeConfig {
        enabled: true,
        provider: Some(SemanticRuntimeProvider::OpenAi),
        model: Some("text-embedding-3-small".to_owned()),
        strict_mode: false,
        openai_compat_endpoint: None,
    };
    let invalid_credentials = SemanticRuntimeCredentials::default();
    let error = index_repository_with_semantic_executor(
        "repo-001",
        &workspace_root,
        &db_path,
        IndexMode::Full,
        &invalid_runtime,
        &invalid_credentials,
        &executor,
    )
    .expect_err("missing provider credentials should fail semantic indexing");
    assert!(
        matches!(error, FriggError::InvalidInput(_)),
        "expected invalid input from semantic startup validation, got {error}"
    );
    assert!(
        error
            .to_string()
            .contains("semantic runtime validation failed code=invalid_params"),
        "unexpected semantic validation error: {error}"
    );

    let after = storage
        .load_semantic_embeddings_for_repository_snapshot("repo-001", &valid_summary.snapshot_id)?;
    assert_eq!(before, after);

    cleanup_workspace(&workspace_root);
    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn semantic_indexing_failure_rolls_back_new_manifest_snapshot() -> FriggResult<()> {
    let db_path = temp_db_path("semantic-failure-rolls-back-manifest");
    let workspace_root = temp_workspace_root("semantic-failure-rolls-back-manifest");
    prepare_workspace(&workspace_root, &[("src/main.rs", "pub fn stable() {}\n")])?;

    let semantic_runtime = semantic_runtime_enabled_openai();
    let credentials = SemanticRuntimeCredentials {
        openai_api_key: Some("test-openai-key".to_owned()),
        gemini_api_key: None,
        openai_compat_api_key: None,
    };
    let executor = FixtureSemanticEmbeddingExecutor;
    let first = index_repository_with_semantic_executor(
        "repo-001",
        &workspace_root,
        &db_path,
        IndexMode::Full,
        &semantic_runtime,
        &credentials,
        &executor,
    )?;

    fs::write(
        workspace_root.join("src/main.rs"),
        "pub fn changed_after_failure() {}\n",
    )
    .map_err(FriggError::Io)?;

    let plan = build_index_plan_for_tests(
        "repo-001",
        &workspace_root,
        &db_path,
        IndexMode::Full,
        &semantic_runtime,
        &[],
    )?;
    assert_eq!(
        plan.previous_snapshot_id.as_deref(),
        Some(first.snapshot_id.as_str())
    );
    assert!(matches!(
        &plan.snapshot_plan,
        super::super::ManifestSnapshotPlan::PersistNew {
            rollback_on_semantic_failure: true,
            ..
        }
    ));
    assert_eq!(plan.semantic_refresh.mode, SemanticRefreshMode::FullRebuild);
    assert_eq!(plan.semantic_refresh.records_manifest.len(), 1);

    let error = index_repository_with_semantic_executor(
        "repo-001",
        &workspace_root,
        &db_path,
        IndexMode::Full,
        &semantic_runtime,
        &credentials,
        &FailingSemanticEmbeddingExecutor,
    )
    .expect_err("failing semantic executor should abort index");
    assert!(
        error
            .to_string()
            .contains("semantic embedding batch failed batch_index=0 total_batches=1"),
        "unexpected semantic failure: {error}"
    );
    assert!(
        error.to_string().contains("phase=semantic_refresh"),
        "semantic execution failures should surface the planned phase: {error}"
    );

    let storage = Storage::new(&db_path);
    let latest = storage
        .load_latest_manifest_for_repository("repo-001")?
        .expect("expected previous manifest snapshot to remain active");
    assert_eq!(
        latest.snapshot_id, first.snapshot_id,
        "failed semantic index must not advance the latest manifest snapshot"
    );
    let semantic_rows =
        storage.load_semantic_embeddings_for_repository_snapshot("repo-001", &first.snapshot_id)?;
    assert!(
        !semantic_rows.is_empty(),
        "previous semantic rows should remain intact after rollback"
    );

    cleanup_workspace(&workspace_root);
    cleanup_db(&db_path);
    Ok(())
}

/// Indexes the repository without embeddings, `edits` times with a new edit or once as it is, while
/// the run that asks for embeddings waits for them.
struct IndexingSemanticEmbeddingExecutor {
    workspace_root: PathBuf,
    db_path: PathBuf,
    edits: usize,
    fails: bool,
}

impl SemanticRuntimeEmbeddingExecutor for IndexingSemanticEmbeddingExecutor {
    fn embed_documents<'a>(
        &'a self,
        provider: SemanticRuntimeProvider,
        model: &'a str,
        input: Vec<String>,
        trace_id: Option<String>,
    ) -> Pin<Box<dyn Future<Output = FriggResult<Vec<Vec<f32>>>> + Send + 'a>> {
        let (root, db_path, edits) = (
            self.workspace_root.clone(),
            self.db_path.clone(),
            self.edits,
        );
        let (done, is_done) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for edit in 0..edits.max(1) {
                if edits > 0 {
                    let source = format!("pub fn edit_{edit}() {{}}\n");
                    fs::write(root.join("src/main.rs"), source).expect("edit");
                    let class = format!("<?php\nclass Mail{edit} extends Mailer {{}}\n");
                    // Every second edit adds a file, which changes more rows.
                    fs::write(root.join(format!("app/Mail{}.php", edit / 2)), class)
                        .expect("edit or add a file");
                }
                assert_changed_run_equals_new_index(&root, &db_path, &format!("edit {edit}"))
                    .expect("index beside the embeddings");
            }
            _ = done.send(());
        });
        is_done
            .recv_timeout(std::time::Duration::from_secs(30))
            .expect("other runs must not wait for the embeddings");
        if self.fails {
            FailingSemanticEmbeddingExecutor.embed_documents(provider, model, input, trace_id)
        } else {
            FixtureSemanticEmbeddingExecutor.embed_documents(provider, model, input, trace_id)
        }
    }
}

#[test]
fn edits_are_indexed_while_embeddings_are_computed() -> FriggResult<()> {
    let db_path = temp_db_path("semantic-edits-meanwhile");
    let workspace_root = temp_workspace_root("semantic-edits-meanwhile");
    prepare_workspace(
        &workspace_root,
        &[
            ("src/main.rs", "pub fn first() {}\n"),
            ("app/Mailer.php", "<?php\nclass Mailer {}\n"),
        ],
    )?;
    let embedded = index_repository_with_semantic_executor(
        "repo-001",
        &workspace_root,
        &db_path,
        IndexMode::Full,
        &semantic_runtime_enabled_openai(),
        &SemanticRuntimeCredentials {
            openai_api_key: Some("test-openai-key".to_owned()),
            ..SemanticRuntimeCredentials::default()
        },
        &IndexingSemanticEmbeddingExecutor {
            workspace_root: workspace_root.clone(),
            db_path: db_path.clone(),
            edits: DEFAULT_RETAINED_MANIFEST_SNAPSHOTS + 2,
            fails: false,
        },
    )?;

    let storage = Storage::new(&db_path);
    let latest = storage.load_latest_manifest_snapshot_id("repo-001")?;
    assert_ne!(latest.as_ref(), Some(&embedded.snapshot_id));
    // So many edits prune the first snapshot, but its embeddings are of no use without it.
    assert_eq!(
        storage.load_latest_manifest_snapshot_id_with_semantic_embeddings_for_repository_model(
            "repo-001",
            "openai",
            "text-embedding-3-small",
        )?,
        Some(embedded.snapshot_id)
    );
    let snapshots: i64 = rusqlite::Connection::open(&db_path)
        .and_then(|db| db.query_row("SELECT COUNT(*) FROM snapshot", [], |row| row.get(0)))
        .expect("count snapshots");
    assert_eq!(snapshots, DEFAULT_RETAINED_MANIFEST_SNAPSHOTS as i64 + 1);
    let step = "after the embeddings";
    let unchanged = assert_changed_run_equals_new_index(&workspace_root, &db_path, step)?;
    assert_eq!(Some(unchanged.snapshot_id), latest);

    cleanup_workspace(&workspace_root);
    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn failed_embeddings_keep_a_snapshot_that_another_run_reported() -> FriggResult<()> {
    let db_path = temp_db_path("semantic-failure-beside-run");
    let workspace_root = temp_workspace_root("semantic-failure-beside-run");
    prepare_workspace(&workspace_root, &[("src/main.rs", "pub fn first() {}\n")])?;
    index_repository_with_semantic_executor(
        "repo-001",
        &workspace_root,
        &db_path,
        IndexMode::Full,
        &semantic_runtime_enabled_openai(),
        &SemanticRuntimeCredentials {
            openai_api_key: Some("test-openai-key".to_owned()),
            ..SemanticRuntimeCredentials::default()
        },
        &IndexingSemanticEmbeddingExecutor {
            workspace_root: workspace_root.clone(),
            db_path: db_path.clone(),
            edits: 0,
            fails: true,
        },
    )
    .expect_err("the provider fails");

    let latest = Storage::new(&db_path).load_latest_manifest_snapshot_id("repo-001")?;
    assert!(latest.is_some(), "the other run found this index current");

    cleanup_workspace(&workspace_root);
    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn semantic_indexing_changed_only_updates_only_changed_paths() -> FriggResult<()> {
    let db_path = temp_db_path("semantic-changed-only-updates");
    let workspace_root = temp_workspace_root("semantic-changed-only-updates");
    prepare_workspace(
        &workspace_root,
        &[
            ("src/main.rs", "pub fn main_api() { println!(\"main\"); }\n"),
            ("src/lib.rs", "pub fn stable_lib() -> u64 { 7 }\n"),
        ],
    )?;

    let semantic_runtime = semantic_runtime_enabled_openai();
    let credentials = SemanticRuntimeCredentials {
        openai_api_key: Some("test-openai-key".to_owned()),
        gemini_api_key: None,
        openai_compat_api_key: None,
    };
    let first_executor = CountingSemanticEmbeddingExecutor::default();
    let first = index_repository_with_semantic_executor(
        "repo-001",
        &workspace_root,
        &db_path,
        IndexMode::Full,
        &semantic_runtime,
        &credentials,
        &first_executor,
    )?;
    let first_inputs = first_executor.observed_inputs();
    assert!(!first.snapshot_id.is_empty());
    assert_eq!(first_inputs.len(), 2);

    fs::write(
        workspace_root.join("src/lib.rs"),
        "pub fn changed_lib() -> u64 { 9 }\n",
    )
    .map_err(FriggError::Io)?;

    let second_executor = CountingSemanticEmbeddingExecutor::default();
    let second = index_repository_with_semantic_executor(
        "repo-001",
        &workspace_root,
        &db_path,
        IndexMode::ChangedOnly,
        &semantic_runtime,
        &credentials,
        &second_executor,
    )?;
    let second_inputs = second_executor.observed_inputs();
    assert_eq!(second.files_changed, 1);
    assert!(second.snapshot_id != first.snapshot_id);
    assert_eq!(second_inputs.len(), 1);
    assert!(
        second_inputs[0].contains("changed_lib"),
        "changed-only semantic indexing should embed only modified path chunks"
    );

    let storage = Storage::new(&db_path);
    let semantic_rows = storage
        .load_semantic_embeddings_for_repository_snapshot("repo-001", &second.snapshot_id)?;
    assert!(
        semantic_rows.len() >= 2,
        "expected unchanged and changed semantic rows in the advanced snapshot"
    );
    assert!(
        semantic_rows.iter().any(|record| {
            record.path == "src/main.rs" && record.content_text.contains("main_api")
        }),
        "unchanged semantic rows should advance into the new snapshot"
    );
    assert!(
        semantic_rows.iter().any(|record| {
            record.path == "src/lib.rs" && record.content_text.contains("changed_lib")
        }),
        "changed semantic rows should be replaced in the new snapshot"
    );
    assert!(
        semantic_rows.iter().all(|record| {
            !(record.path == "src/lib.rs" && record.content_text.contains("stable_lib"))
        }),
        "stale semantic chunks for modified paths should be removed from the advanced snapshot"
    );

    cleanup_workspace(&workspace_root);
    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn semantic_full_rebuild_reuses_existing_chunk_embeddings() -> FriggResult<()> {
    let db_path = temp_db_path("semantic-full-reuses-existing-chunks");
    let workspace_root = temp_workspace_root("semantic-full-reuses-existing-chunks");
    prepare_workspace(
        &workspace_root,
        &[("src/main.rs", "pub fn reusable_chunk() {}\n")],
    )?;

    let semantic_runtime = semantic_runtime_enabled_openai();
    let credentials = SemanticRuntimeCredentials {
        openai_api_key: Some("test-openai-key".to_owned()),
        gemini_api_key: None,
        openai_compat_api_key: None,
    };
    let first_executor = CountingSemanticEmbeddingExecutor::default();
    let first = index_repository_with_semantic_executor(
        "repo-001",
        &workspace_root,
        &db_path,
        IndexMode::Full,
        &semantic_runtime,
        &credentials,
        &first_executor,
    )?;
    assert_eq!(first_executor.observed_inputs().len(), 1);

    let second_executor = CountingSemanticEmbeddingExecutor::default();
    let second = index_repository_with_semantic_executor(
        "repo-001",
        &workspace_root,
        &db_path,
        IndexMode::Full,
        &semantic_runtime,
        &credentials,
        &second_executor,
    )?;
    assert_eq!(second.snapshot_id, first.snapshot_id);
    assert!(
        second_executor.observed_inputs().is_empty(),
        "unchanged full rebuild should reuse existing chunk embeddings"
    );

    let storage = Storage::new(&db_path);
    let semantic_rows = storage
        .load_semantic_embeddings_for_repository_snapshot("repo-001", &second.snapshot_id)?;
    assert_eq!(semantic_rows.len(), 1);
    assert_eq!(semantic_rows[0].content_text, "pub fn reusable_chunk() {}");

    cleanup_workspace(&workspace_root);
    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn semantic_changed_only_reuses_unchanged_chunks_inside_changed_file() -> FriggResult<()> {
    let db_path = temp_db_path("semantic-changed-only-reuses-file-chunks");
    let workspace_root = temp_workspace_root("semantic-changed-only-reuses-file-chunks");
    let stable_chunk = "a".repeat(SEMANTIC_CHUNK_MAX_CHARS);
    let original_tail = "b".repeat(64);
    let changed_tail = "c".repeat(65);
    prepare_workspace(
        &workspace_root,
        &[(
            "src/main.rs",
            format!("{stable_chunk}{original_tail}").as_str(),
        )],
    )?;

    let semantic_runtime = semantic_runtime_enabled_openai();
    let credentials = SemanticRuntimeCredentials {
        openai_api_key: Some("test-openai-key".to_owned()),
        gemini_api_key: None,
        openai_compat_api_key: None,
    };
    let first_executor = CountingSemanticEmbeddingExecutor::default();
    let first = index_repository_with_semantic_executor(
        "repo-001",
        &workspace_root,
        &db_path,
        IndexMode::Full,
        &semantic_runtime,
        &credentials,
        &first_executor,
    )?;
    assert_eq!(
        first_executor.observed_inputs(),
        vec![
            format!("path: src/main.rs\nlanguage: rust\n\n{stable_chunk}"),
            format!("path: src/main.rs\nlanguage: rust\n\n{original_tail}"),
        ],
        "embed batch uses path+language envelope; stored body remains pure source"
    );

    fs::write(
        workspace_root.join("src/main.rs"),
        format!("{stable_chunk}{changed_tail}"),
    )
    .map_err(FriggError::Io)?;
    let second_executor = CountingSemanticEmbeddingExecutor::default();
    let second = index_repository_with_semantic_executor(
        "repo-001",
        &workspace_root,
        &db_path,
        IndexMode::ChangedOnly,
        &semantic_runtime,
        &credentials,
        &second_executor,
    )?;
    assert_ne!(second.snapshot_id, first.snapshot_id);
    assert_eq!(
        second_executor.observed_inputs(),
        vec![format!(
            "path: src/main.rs\nlanguage: rust\n\n{changed_tail}"
        )],
        "only the modified tail chunk should be embedded (with envelope)"
    );

    let storage = Storage::new(&db_path);
    let semantic_rows = storage
        .load_semantic_embeddings_for_repository_snapshot("repo-001", &second.snapshot_id)?;
    assert_eq!(semantic_rows.len(), 2);
    assert!(
        semantic_rows
            .iter()
            .any(|record| record.content_text == stable_chunk),
        "unchanged first chunk should advance into the new snapshot"
    );
    assert!(
        semantic_rows
            .iter()
            .any(|record| record.content_text == changed_tail),
        "changed tail chunk should be embedded into the new snapshot"
    );

    cleanup_workspace(&workspace_root);
    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn semantic_changed_only_deletes_rows_for_changed_file_that_fails_semantic_read() -> FriggResult<()>
{
    let db_path = temp_db_path("semantic-changed-only-unreadable-deletes");
    let workspace_root = temp_workspace_root("semantic-changed-only-unreadable-deletes");
    prepare_workspace(
        &workspace_root,
        &[
            ("src/main.rs", "pub fn main_api() { println!(\"main\"); }\n"),
            ("src/lib.rs", "pub fn stable_lib() -> u64 { 7 }\n"),
        ],
    )?;

    let semantic_runtime = semantic_runtime_enabled_openai();
    let credentials = SemanticRuntimeCredentials {
        openai_api_key: Some("test-openai-key".to_owned()),
        gemini_api_key: None,
        openai_compat_api_key: None,
    };

    let first = index_repository_with_semantic_executor(
        "repo-001",
        &workspace_root,
        &db_path,
        IndexMode::Full,
        &semantic_runtime,
        &credentials,
        &CountingSemanticEmbeddingExecutor::default(),
    )?;
    assert!(!first.snapshot_id.is_empty());

    fs::write(
        workspace_root.join("src/lib.rs"),
        b"pub fn changed() {} // \xff\xfe invalid utf8 \xff".as_slice(),
    )
    .map_err(FriggError::Io)?;

    let second = index_repository_with_semantic_executor(
        "repo-001",
        &workspace_root,
        &db_path,
        IndexMode::ChangedOnly,
        &semantic_runtime,
        &credentials,
        &CountingSemanticEmbeddingExecutor::default(),
    )?;
    assert_eq!(
        second.files_changed, 1,
        "the invalid-utf8 rewrite should be detected as a manifest change"
    );

    let storage = Storage::new(&db_path);
    let semantic_rows = storage
        .load_semantic_embeddings_for_repository_snapshot("repo-001", &second.snapshot_id)?;
    assert!(
        semantic_rows.iter().all(
            |record| record.path != "src/lib.rs" && !record.content_text.contains("stable_lib")
        ),
        "existing semantic rows for a changed file that fails to read must be deleted rather than retained as stale evidence"
    );
    assert!(
        semantic_rows
            .iter()
            .any(|record| record.path == "src/main.rs"),
        "unrelated semantic rows must remain intact"
    );

    cleanup_workspace(&workspace_root);
    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn semantic_indexing_leaves_out_files_that_are_not_utf8() -> FriggResult<()> {
    use crate::manifest_validation::{RepositorySemanticFreshness, repository_freshness_status};

    let db_path = temp_db_path("semantic-not-utf8");
    let workspace_root = temp_workspace_root("semantic-not-utf8");
    prepare_workspace(
        &workspace_root,
        &[("src/main.rs", "pub fn main_api() {}\n")],
    )?;
    let notes = workspace_root.join("notes.txt");
    let utf16 = b"\xff\xfeh\0i\0\n\0";
    fs::write(&notes, utf16).map_err(FriggError::Io)?;

    let semantic_runtime = semantic_runtime_enabled_openai();
    let credentials = SemanticRuntimeCredentials {
        openai_api_key: Some("test-openai-key".to_owned()),
        gemini_api_key: None,
        openai_compat_api_key: None,
    };
    let executor = CountingSemanticEmbeddingExecutor::default();
    let storage = Storage::new(&db_path);
    // Indexes, then returns the files left out, the files with chunks, the number of texts embedded
    // so far, and the freshness the server sees.
    let index = |mode| -> FriggResult<_> {
        let summary = index_repository_with_semantic_executor(
            "repo-001",
            &workspace_root,
            &db_path,
            mode,
            &semantic_runtime,
            &credentials,
            &executor,
        )?;
        let left_out = summary
            .diagnostics
            .entries
            .into_iter()
            .filter_map(|diagnostic| diagnostic.path)
            .collect::<Vec<_>>();
        let embedded = storage
            .load_semantic_embeddings_for_repository_snapshot("repo-001", &summary.snapshot_id)?
            .into_iter()
            .map(|record| record.path)
            .collect::<Vec<_>>();
        let freshness = repository_freshness_status(
            &storage,
            "repo-001",
            &workspace_root,
            &semantic_runtime,
            &Default::default(),
            |_| false,
        )?;
        Ok((
            left_out,
            embedded,
            executor.observed_inputs().len(),
            freshness.semantic,
        ))
    };
    let ready = RepositorySemanticFreshness::Ready;
    let only_main = vec!["src/main.rs".to_owned()];
    let both = vec!["notes.txt".to_owned(), "src/main.rs".to_owned()];

    assert_eq!(
        index(IndexMode::Full)?,
        (vec![notes.clone()], only_main.clone(), 1, ready.clone())
    );
    assert_eq!(
        index(IndexMode::ChangedOnly)?,
        (Vec::new(), only_main.clone(), 1, ready.clone()),
        "an unchanged file that was left out must not cause more work"
    );

    fs::write(&notes, "hello\n").map_err(FriggError::Io)?;
    assert_eq!(
        index(IndexMode::ChangedOnly)?,
        (Vec::new(), both, 2, ready.clone())
    );

    fs::write(&notes, utf16).map_err(FriggError::Io)?;
    assert_eq!(
        index(IndexMode::ChangedOnly)?,
        (vec![notes.clone()], only_main, 2, ready),
        "the chunks of the readable version must go"
    );

    fs::remove_file(workspace_root.join("src/main.rs")).map_err(FriggError::Io)?;
    assert_eq!(
        index(IndexMode::ChangedOnly)?,
        (
            Vec::new(),
            Vec::new(),
            2,
            RepositorySemanticFreshness::NoEligibleEntries
        ),
        "a repository with nothing to embed is complete"
    );

    cleanup_workspace(&workspace_root);
    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn semantic_indexing_repeated_changed_only_cycles_keep_live_corpus_bounded() -> FriggResult<()> {
    let db_path = temp_db_path("semantic-changed-only-bounded");
    let workspace_root = temp_workspace_root("semantic-changed-only-bounded");
    prepare_workspace(
        &workspace_root,
        &[
            ("src/main.rs", "pub fn main_api() { println!(\"main\"); }\n"),
            ("src/lib.rs", "pub fn changed_lib_0() -> u64 { 0 }\n"),
        ],
    )?;

    let semantic_runtime = semantic_runtime_enabled_openai();
    let credentials = SemanticRuntimeCredentials {
        openai_api_key: Some("test-openai-key".to_owned()),
        gemini_api_key: None,
        openai_compat_api_key: None,
    };

    let first = index_repository_with_semantic_executor(
        "repo-001",
        &workspace_root,
        &db_path,
        IndexMode::Full,
        &semantic_runtime,
        &credentials,
        &FixtureSemanticEmbeddingExecutor,
    )?;
    let storage = Storage::new(&db_path);
    let baseline_health = storage.audit_semantic_embedding_partition(
        "repo-001",
        "openai",
        "text-embedding-3-small",
    )?;
    assert!(baseline_health.embeddings_valid);
    assert_eq!(
        baseline_health.covered_snapshot_id.as_deref(),
        Some(first.snapshot_id.as_str())
    );

    for idx in 1usize..=12 {
        fs::write(
            workspace_root.join("src/lib.rs"),
            format!("pub fn changed_lib_{idx}() -> u64 {{ {idx} }}\n"),
        )
        .map_err(FriggError::Io)?;

        let executor = CountingSemanticEmbeddingExecutor::default();
        let summary = index_repository_with_semantic_executor(
            "repo-001",
            &workspace_root,
            &db_path,
            IndexMode::ChangedOnly,
            &semantic_runtime,
            &credentials,
            &executor,
        )?;
        let observed_inputs = executor.observed_inputs();
        assert_eq!(observed_inputs.len(), 1);
        assert!(
            observed_inputs[0].contains(&format!("changed_lib_{idx}")),
            "changed-only semantic indexing should only re-embed the touched file"
        );

        let semantic_rows = storage
            .load_semantic_embeddings_for_repository_snapshot("repo-001", &summary.snapshot_id)?;
        assert!(
            semantic_rows
                .iter()
                .any(|record| record.path == "src/main.rs"
                    && record.content_text.contains("main_api")),
            "unchanged live semantic rows should remain present after cycle {idx}"
        );
        assert!(
            semantic_rows.iter().any(|record| {
                record.path == "src/lib.rs"
                    && record.content_text.contains(&format!("changed_lib_{idx}"))
            }),
            "changed live semantic row should update after cycle {idx}"
        );
        assert!(
            semantic_rows.iter().all(|record| {
                !(record.path == "src/lib.rs"
                    && record
                        .content_text
                        .contains(&format!("changed_lib_{}", idx.saturating_sub(1))))
            }),
            "stale changed-only content should not survive cycle {idx}"
        );

        let health = storage.audit_semantic_embedding_partition(
            "repo-001",
            "openai",
            "text-embedding-3-small",
        )?;
        assert!(health.embeddings_valid);
        assert_eq!(
            health.covered_snapshot_id.as_deref(),
            Some(summary.snapshot_id.as_str())
        );
        assert_eq!(
            health.live_embedding_rows,
            baseline_health.live_embedding_rows
        );
        assert!(
            health.retained_manifest_snapshots <= DEFAULT_RETAINED_MANIFEST_SNAPSHOTS,
            "manifest retention should stay bounded after cycle {idx}"
        );
    }

    cleanup_workspace(&workspace_root);
    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn semantic_indexing_index_failure_surfaces_batch_context() -> FriggResult<()> {
    let db_path = temp_db_path("semantic-failure-batch-context");
    let workspace_root = temp_workspace_root("semantic-failure-batch-context");
    prepare_workspace(
        &workspace_root,
        &[("src/main.rs", "pub fn failing_semantic_case() {}\n")],
    )?;

    let semantic_runtime = semantic_runtime_enabled_openai();
    let credentials = SemanticRuntimeCredentials {
        openai_api_key: Some("test-openai-key".to_owned()),
        gemini_api_key: None,
        openai_compat_api_key: None,
    };
    let error = index_repository_with_semantic_executor(
        "repo-001",
        &workspace_root,
        &db_path,
        IndexMode::Full,
        &semantic_runtime,
        &credentials,
        &FailingSemanticEmbeddingExecutor,
    )
    .expect_err("semantic indexing should surface failing batch context");
    let message = error.to_string();
    assert!(
        message.contains("semantic embedding batch failed batch_index=0 total_batches=1"),
        "semantic failure should include batch index context: {message}"
    );
    assert!(
        message.contains("batch_size=1"),
        "semantic failure should include batch size: {message}"
    );
    assert!(
        message.contains("first_chunk=src/main.rs:1-1"),
        "semantic failure should include the first chunk anchor: {message}"
    );
    assert!(
        message.contains("last_chunk=src/main.rs:1-1"),
        "semantic failure should include the last chunk anchor: {message}"
    );
    assert!(
        message.contains("request_context{model=text-embedding-3-small"),
        "semantic failure should preserve provider diagnostics: {message}"
    );

    cleanup_workspace(&workspace_root);
    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn semantic_chunk_candidates_include_docs_and_fixture_text_sources() -> FriggResult<()> {
    let workspace_root = temp_workspace_root("semantic-chunk-doc-sources");
    prepare_workspace(
        &workspace_root,
        &[
            ("README.md", "# Frigg\nsemantic runtime docs\n"),
            (
                "contracts/errors.md",
                "# Errors\ninvalid_params maps to -32602\n",
            ),
            (
                "fixtures/playbooks/deep-search-suite-core.playbook.json",
                "{\n  \"playbook_id\": \"suite-core\"\n}\n",
            ),
            ("src/lib.rs", "pub fn semantic_runtime() {}\n"),
        ],
    )?;

    let manifest = ManifestBuilder::default().build(&workspace_root)?;
    let chunks =
        build_semantic_chunk_candidates("repo-001", &workspace_root, "snapshot-001", &manifest)?
            .candidates;

    assert!(
        chunks.iter().any(|chunk| {
            chunk.path.as_ref() == "README.md" && chunk.language.as_ref() == "markdown"
        }),
        "README.md should participate in semantic chunking"
    );
    assert!(
        chunks.iter().any(|chunk| {
            chunk.path.as_ref() == "contracts/errors.md" && chunk.language.as_ref() == "markdown"
        }),
        "contract markdown should participate in semantic chunking"
    );
    assert!(
        chunks.iter().any(|chunk| {
            chunk.path.as_ref() == "fixtures/playbooks/deep-search-suite-core.playbook.json"
                && chunk.language.as_ref() == "json"
        }),
        "fixture json should participate in semantic chunking"
    );
    assert!(
        chunks.iter().any(|chunk| {
            chunk.path.as_ref() == "src/lib.rs" && chunk.language.as_ref() == "rust"
        }),
        "source files should remain in semantic chunking"
    );

    cleanup_workspace(&workspace_root);
    Ok(())
}

#[test]
fn semantic_chunk_candidates_include_playbook_markdown_under_generic_policy() -> FriggResult<()> {
    let workspace_root = temp_workspace_root("semantic-chunk-skip-playbooks");
    prepare_workspace(
        &workspace_root,
        &[
            (
                "playbooks/hybrid-search-context-retrieval.md",
                "# Playbook\nquery echo\n",
            ),
            ("contracts/errors.md", "# Errors\ninvalid_params\n"),
        ],
    )?;

    let manifest = ManifestBuilder::default().build(&workspace_root)?;
    let chunks =
        build_semantic_chunk_candidates("repo-001", &workspace_root, "snapshot-001", &manifest)?
            .candidates;

    assert!(
        chunks
            .iter()
            .any(|chunk| chunk.path.as_ref() == "playbooks/hybrid-search-context-retrieval.md"),
        "playbook markdown should no longer receive a repo-specific semantic exclusion"
    );
    assert!(
        chunks
            .iter()
            .any(|chunk| chunk.path.as_ref() == "contracts/errors.md"),
        "docs markdown should still remain eligible for semantic chunking"
    );

    cleanup_workspace(&workspace_root);
    Ok(())
}

#[test]
fn semantic_chunking_flushes_markdown_headings_into_separate_chunks() {
    let source = [
        "# Hybrid Search Context Retrieval",
        "",
        "semantic runtime strict failure note metadata",
        "",
        "## Expected Return Cues",
        "",
        "semantic_status",
        "semantic_reason",
    ]
    .join("\n");

    let chunks = build_file_semantic_chunks(
        "repo-001",
        "snapshot-001",
        "contracts/hybrid-search.md",
        "markdown",
        &source,
    );

    assert_eq!(chunks.len(), 2);
    assert!(
        chunks[0]
            .content_text
            .starts_with("# Hybrid Search Context Retrieval")
    );
    assert!(
        chunks[1]
            .content_text
            .starts_with("## Expected Return Cues")
    );
    assert_eq!(chunks[0].start_line, 1);
    assert_eq!(chunks[1].start_line, 5);
}

#[test]
fn chunks_have_the_same_ids_in_every_checkout() {
    // `frigg cache load` renames the repository, and ids decide which embeddings are reused.
    let ids = |repository_id: &str| {
        let source = "# Install\n\nsteps\n\n## Use\n\ncommands";
        build_file_semantic_chunks(
            repository_id,
            "snapshot-001",
            "README.md",
            "markdown",
            source,
        )
        .into_iter()
        .map(|chunk| chunk.chunk_id)
        .collect::<Vec<_>>()
    };
    let here = ids("checkout-here");
    assert_eq!(here.len(), 2);
    assert_ne!(here[0], here[1]);
    assert_eq!(here, ids("checkout-there"));
}

#[test]
fn semantic_chunking_splits_oversized_single_line_inputs() {
    let source = "x".repeat(SEMANTIC_CHUNK_MAX_CHARS * 2 + 17);

    let chunks = build_file_semantic_chunks(
        "repo-001",
        "snapshot-001",
        "fixtures/huge.yaml",
        "yaml",
        &source,
    );

    assert_eq!(chunks.len(), 3);
    assert_eq!(chunks[0].start_line, 1);
    assert_eq!(chunks[0].end_line, 1);
    assert_eq!(chunks[1].start_line, 1);
    assert_eq!(chunks[1].end_line, 1);
    assert_eq!(chunks[2].start_line, 1);
    assert_eq!(chunks[2].end_line, 1);
    assert!(
        chunks
            .iter()
            .all(|chunk| chunk.content_text.chars().count() <= SEMANTIC_CHUNK_MAX_CHARS)
    );
    assert_eq!(
        chunks
            .iter()
            .map(|chunk| chunk.content_text.len())
            .sum::<usize>(),
        source.len()
    );
}

#[test]
fn semantic_chunking_skips_blank_oversized_segments() {
    let source = format!("{}a", " ".repeat(SEMANTIC_CHUNK_MAX_CHARS));

    let chunks = build_file_semantic_chunks(
        "repo-001",
        "snapshot-001",
        "fixtures/mostly-blank.yaml",
        "yaml",
        &source,
    );

    assert_eq!(chunks.len(), 1);
    assert_eq!(chunks[0].chunk_index, 0);
    assert_eq!(chunks[0].content_text, "a");
}

#[test]
fn semantic_chunking_anchors_end_line_to_embedded_segment_text() {
    let source = format!(
        "{}\n\n{}",
        "a".repeat(SEMANTIC_CHUNK_MAX_CHARS),
        "b".repeat(10)
    );

    let chunks = build_file_semantic_chunks(
        "repo-001",
        "snapshot-001",
        "fixtures/trailing-blank.yaml",
        "yaml",
        &source,
    );

    assert_eq!(chunks.len(), 2);
    assert_eq!(chunks[0].start_line, 1);
    assert_eq!(chunks[0].end_line, 1);
    assert_eq!(chunks[1].start_line, 2);
    assert_eq!(chunks[1].end_line, 3);
}

#[cfg(unix)]
#[test]
fn semantic_chunk_build_fails_for_unreadable_manifest_file() -> FriggResult<()> {
    let workspace_root = temp_workspace_root("semantic-unreadable-manifest-file");
    prepare_workspace(
        &workspace_root,
        &[("src/private.rs", "pub fn hidden() {}\n")],
    )?;
    let manifest = ManifestBuilder::default().build(&workspace_root)?;
    let unreadable_path = workspace_root.join("src/private.rs");
    set_file_mode(&unreadable_path, 0o000)?;

    let result =
        build_semantic_chunk_candidates("repo-001", &workspace_root, "snapshot-001", &manifest);
    assert!(
        result.is_err(),
        "unreadable semantic manifest file should fail chunk build"
    );
    let error = result
        .err()
        .expect("checked unreadable semantic manifest file error");

    set_file_mode(&unreadable_path, 0o644)?;
    cleanup_workspace(&workspace_root);

    assert!(
        matches!(error, FriggError::Io(_)),
        "expected unreadable semantic file to surface as IO error, got {error:?}"
    );
    Ok(())
}

#[test]
fn semantic_chunk_language_supports_blade_paths() {
    assert_eq!(
        semantic_chunk_language_for_path(Path::new("resources/views/welcome.blade.php")),
        Some("blade")
    );
}

#[cfg(unix)]
#[test]
fn index_continues_with_read_diagnostics_for_unreadable_files() -> FriggResult<()> {
    let db_path = temp_db_path("incremental-unreadable-db");
    let workspace_root = temp_workspace_root("incremental-unreadable-workspace");
    prepare_workspace(
        &workspace_root,
        &[
            ("src/main.rs", "fn main() {}\n"),
            ("src/private.rs", "pub fn hidden() {}\n"),
        ],
    )?;

    let unreadable_path = workspace_root.join("src/private.rs");
    set_file_mode(&unreadable_path, 0o000)?;

    let first =
        index_repository_without_semantic("repo-001", &workspace_root, &db_path, IndexMode::Full)?;
    let second =
        index_repository_without_semantic("repo-001", &workspace_root, &db_path, IndexMode::Full)?;

    assert_eq!(first.snapshot_id, second.snapshot_id);
    assert_eq!(first.files_scanned, 1);
    assert_eq!(first.files_changed, 1);
    assert_eq!(first.files_deleted, 0);
    assert_eq!(first.diagnostics.entries, second.diagnostics.entries);
    assert_eq!(first.diagnostics.total_count(), 1);
    assert_eq!(
        first
            .diagnostics
            .count_by_kind(ManifestDiagnosticKind::Read),
        1
    );
    assert_eq!(
        first
            .diagnostics
            .count_by_kind(ManifestDiagnosticKind::Walk),
        0
    );
    assert_eq!(
        first.diagnostics.entries[0].path.as_deref(),
        Some(unreadable_path.as_path())
    );
    assert_eq!(
        first.diagnostics.entries[0].kind,
        ManifestDiagnosticKind::Read
    );
    assert!(
        !first.diagnostics.entries[0].message.is_empty(),
        "read diagnostics should include an error message"
    );

    set_file_mode(&unreadable_path, 0o644)?;
    cleanup_workspace(&workspace_root);
    cleanup_db(&db_path);
    Ok(())
}

#[cfg(unix)]
#[test]
fn changed_only_reuses_previous_digests_for_unchanged_unreadable_files() -> FriggResult<()> {
    let db_path = temp_db_path("incremental-changed-unreadable-db");
    let workspace_root = temp_workspace_root("incremental-changed-unreadable-workspace");
    prepare_workspace(
        &workspace_root,
        &[
            ("src/main.rs", "fn main() {}\n"),
            ("src/private.rs", "pub fn hidden() {}\n"),
        ],
    )?;

    let first =
        index_repository_without_semantic("repo-001", &workspace_root, &db_path, IndexMode::Full)?;
    let unreadable_path = workspace_root.join("src/private.rs");
    set_file_mode(&unreadable_path, 0o000)?;

    let second = index_repository_without_semantic(
        "repo-001",
        &workspace_root,
        &db_path,
        IndexMode::ChangedOnly,
    )?;

    assert_eq!(second.snapshot_id, first.snapshot_id);
    assert_eq!(second.files_scanned, 2);
    assert_eq!(second.files_changed, 0);
    assert_eq!(second.files_deleted, 0);
    // It could have another text of the same size by now.
    let unread = second.diagnostics.entries.iter();
    let unread = unread.map(|diagnostic| (diagnostic.kind, diagnostic.path.as_deref()));
    assert_eq!(
        unread.collect::<Vec<_>>(),
        [(
            ManifestDiagnosticKind::Read,
            Some(unreadable_path.as_path())
        )]
    );

    set_file_mode(&unreadable_path, 0o644)?;
    cleanup_workspace(&workspace_root);
    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn index_plan_full_mode_marks_semantic_full_rebuild_when_enabled() -> FriggResult<()> {
    let db_path = temp_db_path("index-plan-semantic-full-db");
    let workspace_root = temp_workspace_root("index-plan-semantic-full-workspace");
    prepare_workspace(
        &workspace_root,
        &[("src/main.rs", "pub fn semantic_full() {}\n")],
    )?;

    let plan = build_index_plan_for_tests(
        "repo-001",
        &workspace_root,
        &db_path,
        IndexMode::Full,
        &semantic_runtime_enabled_openai(),
        &[],
    )?;

    assert_eq!(plan.semantic_refresh.mode, SemanticRefreshMode::FullRebuild);
    assert_eq!(plan.semantic_refresh.records_manifest.len(), 1);
    assert!(plan.semantic_refresh.changed_paths.is_empty());
    assert!(plan.semantic_refresh.deleted_paths.is_empty());

    cleanup_workspace(&workspace_root);
    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn index_plan_changed_only_marks_incremental_semantic_refresh_for_deltas() -> FriggResult<()> {
    let db_path = temp_db_path("index-plan-semantic-delta-db");
    let workspace_root = temp_workspace_root("index-plan-semantic-delta-workspace");
    prepare_workspace(
        &workspace_root,
        &[("src/main.rs", "pub fn semantic_delta() {}\n")],
    )?;

    let semantic_runtime = semantic_runtime_enabled_openai();
    let credentials = SemanticRuntimeCredentials {
        openai_api_key: Some("test-openai-key".to_owned()),
        gemini_api_key: None,
        openai_compat_api_key: None,
    };
    let executor = FixtureSemanticEmbeddingExecutor;
    let _summary = index_repository_with_semantic_executor(
        "repo-001",
        &workspace_root,
        &db_path,
        IndexMode::Full,
        &semantic_runtime,
        &credentials,
        &executor,
    )?;

    fs::write(
        workspace_root.join("src/main.rs"),
        "pub fn semantic_delta() { println!(\"changed\"); }\n",
    )
    .map_err(FriggError::Io)?;

    let plan = build_index_plan_for_tests(
        "repo-001",
        &workspace_root,
        &db_path,
        IndexMode::ChangedOnly,
        &semantic_runtime,
        &[],
    )?;

    assert_eq!(
        plan.semantic_refresh.mode,
        SemanticRefreshMode::IncrementalAdvance
    );
    assert_eq!(plan.semantic_refresh.records_manifest.len(), 1);
    assert_eq!(
        plan.semantic_refresh.changed_paths,
        vec!["src/main.rs".to_owned()]
    );
    assert!(plan.semantic_refresh.deleted_paths.is_empty());

    cleanup_workspace(&workspace_root);
    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn incremental_semantic_advance_deletes_changed_unreadable_rows() -> FriggResult<()> {
    let db_path = temp_db_path("semantic-advance-unreadable-changed-db");
    let workspace_root = temp_workspace_root("semantic-advance-unreadable-changed-workspace");
    prepare_workspace(
        &workspace_root,
        &[("src/main.rs", "pub fn semantic_stale_v1() {}\n")],
    )?;

    let semantic_runtime = semantic_runtime_enabled_openai();
    let credentials = SemanticRuntimeCredentials {
        openai_api_key: Some("test-openai-key".to_owned()),
        gemini_api_key: None,
        openai_compat_api_key: None,
    };
    let executor = FixtureSemanticEmbeddingExecutor;
    let first = index_repository_with_semantic_executor(
        "repo-001",
        &workspace_root,
        &db_path,
        IndexMode::Full,
        &semantic_runtime,
        &credentials,
        &executor,
    )?;
    let storage = Storage::new(&db_path);
    let first_rows =
        storage.load_semantic_embeddings_for_repository_snapshot("repo-001", &first.snapshot_id)?;
    assert!(
        first_rows
            .iter()
            .any(|record| record.content_text.contains("semantic_stale_v1")),
        "full semantic pass should persist the original file content"
    );

    fs::write(workspace_root.join("src/main.rs"), [0xff, b'\n']).map_err(FriggError::Io)?;
    let second = index_repository_with_semantic_executor(
        "repo-001",
        &workspace_root,
        &db_path,
        IndexMode::ChangedOnly,
        &semantic_runtime,
        &credentials,
        &executor,
    )?;

    assert_ne!(second.snapshot_id, first.snapshot_id);
    assert!(
        storage
            .load_semantic_embeddings_for_repository_snapshot("repo-001", &first.snapshot_id)?
            .is_empty(),
        "advance must delete old chunks for changed files that cannot be re-read"
    );
    assert!(
        storage
            .load_semantic_embeddings_for_repository_snapshot("repo-001", &second.snapshot_id)?
            .is_empty(),
        "unreadable changed file should not retain stale rows under the new snapshot"
    );

    cleanup_workspace(&workspace_root);
    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn index_plan_changed_only_reuses_existing_semantic_state_when_workspace_is_unchanged()
-> FriggResult<()> {
    let db_path = temp_db_path("index-plan-semantic-reuse-db");
    let workspace_root = temp_workspace_root("index-plan-semantic-reuse-workspace");
    prepare_workspace(
        &workspace_root,
        &[("src/main.rs", "pub fn semantic_reuse() {}\n")],
    )?;

    let semantic_runtime = semantic_runtime_enabled_openai();
    let credentials = SemanticRuntimeCredentials {
        openai_api_key: Some("test-openai-key".to_owned()),
        gemini_api_key: None,
        openai_compat_api_key: None,
    };
    let executor = FixtureSemanticEmbeddingExecutor;
    let summary = index_repository_with_semantic_executor(
        "repo-001",
        &workspace_root,
        &db_path,
        IndexMode::Full,
        &semantic_runtime,
        &credentials,
        &executor,
    )?;

    let plan = build_index_plan_for_tests(
        "repo-001",
        &workspace_root,
        &db_path,
        IndexMode::ChangedOnly,
        &semantic_runtime,
        &[],
    )?;

    assert_eq!(
        plan.previous_snapshot_id.as_deref(),
        Some(summary.snapshot_id.as_str())
    );
    assert_eq!(plan.files_changed, 0);
    assert_eq!(plan.files_deleted, 0);
    assert!(matches!(
        &plan.snapshot_plan,
        super::super::ManifestSnapshotPlan::ReuseExisting { snapshot_id }
            if snapshot_id == &summary.snapshot_id
    ));
    assert_eq!(
        plan.semantic_refresh.mode,
        SemanticRefreshMode::ReuseExisting
    );
    assert!(plan.semantic_refresh.records_manifest.is_empty());
    assert!(plan.semantic_refresh.changed_paths.is_empty());
    assert!(plan.semantic_refresh.deleted_paths.is_empty());

    cleanup_workspace(&workspace_root);
    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn index_plan_embeds_what_changed_since_the_embedded_snapshot() -> FriggResult<()> {
    let db_path = temp_db_path("index-plan-semantic-stale-db");
    let workspace_root = temp_workspace_root("index-plan-semantic-stale-workspace");
    prepare_workspace(
        &workspace_root,
        &[
            ("src/deleted.rs", "pub fn deleted() {}\n"),
            ("src/edited.rs", "pub fn first() {}\n"),
            ("src/kept.rs", "pub fn kept() {}\n"),
        ],
    )?;
    let embedded = index_with_fixture_embeddings(
        &workspace_root,
        &db_path,
        IndexMode::Full,
        "text-embedding-3-small",
    )?;

    let edited = workspace_root.join("src/edited.rs");
    fs::write(&edited, "pub fn second() {}\n").map_err(FriggError::Io)?;
    index_repository_without_semantic(
        "repo-001",
        &workspace_root,
        &db_path,
        IndexMode::ChangedOnly,
    )?;
    fs::remove_file(workspace_root.join("src/deleted.rs")).map_err(FriggError::Io)?;
    let latest = index_repository_without_semantic(
        "repo-001",
        &workspace_root,
        &db_path,
        IndexMode::ChangedOnly,
    )?;

    // The watcher names the files that changed, opening a repository does not.
    let plans = || {
        [&[][..], &[PathBuf::from("src/edited.rs")]].map(|dirty_path_hints| {
            build_index_plan_for_tests(
                "repo-001",
                &workspace_root,
                &db_path,
                IndexMode::ChangedOnly,
                &semantic_runtime_enabled_openai(),
                dirty_path_hints,
            )
            .expect("plan the embeddings")
        })
    };
    for plan in plans() {
        assert_eq!(plan.previous_snapshot_id, Some(latest.snapshot_id.clone()));
        let refresh = plan.semantic_refresh;
        assert_eq!(refresh.mode, SemanticRefreshMode::IncrementalAdvance);
        assert_eq!(
            refresh.advance_from_snapshot_id,
            Some(embedded.snapshot_id.clone())
        );
        let files = refresh.records_manifest.iter().map(|file| &file.path);
        assert_eq!(files.collect::<Vec<_>>(), [&edited]);
        assert_eq!(refresh.changed_paths, ["src/edited.rs"]);
        assert_eq!(refresh.deleted_paths, ["src/deleted.rs"]);
    }

    // Without the files of the embedded snapshot nobody knows which ones were deleted since then.
    let conn = rusqlite::Connection::open(&db_path).expect("open index database");
    for damage in [
        "UPDATE snapshot SET files = '[]' WHERE snapshot_id = ?1",
        "DELETE FROM snapshot WHERE snapshot_id = ?1",
    ] {
        let damaged = conn.execute(damage, [&embedded.snapshot_id]);
        assert_eq!(damaged, Ok(1), "{damage}");
        for plan in plans() {
            let refresh = plan.semantic_refresh;
            assert_eq!(
                refresh.mode,
                SemanticRefreshMode::FullRebuildFromChangedOnly
            );
            assert_eq!(refresh.records_manifest.len(), 2);
        }
    }

    cleanup_workspace(&workspace_root);
    cleanup_db(&db_path);
    Ok(())
}

fn index_with_fixture_embeddings(
    workspace_root: &Path,
    db_path: &Path,
    mode: IndexMode,
    model: &str,
) -> FriggResult<IndexSummary> {
    index_repository_with_semantic_executor(
        "repo-001",
        workspace_root,
        db_path,
        mode,
        &SemanticRuntimeConfig {
            model: Some(model.to_owned()),
            ..semantic_runtime_enabled_openai()
        },
        &SemanticRuntimeCredentials {
            openai_api_key: Some("test-openai-key".to_owned()),
            ..SemanticRuntimeCredentials::default()
        },
        &FixtureSemanticEmbeddingExecutor,
    )
}

/// All chunks of `model` with their embeddings, without what tells runs apart.
fn stored_embeddings(db_path: &Path, model: &str) -> Vec<String> {
    let conn = rusqlite::Connection::open(db_path).expect("open index database");
    let mut stmt = conn
        .prepare(
            "SELECT json_array(path, chunk_index, chunk_id, language, start_line, end_line,
                               content_hash_blake3, content_text, hex(embedding_blob))
             FROM semantic_chunk LEFT JOIN semantic_chunk_embedding
             USING (repository_id, provider, model, chunk_id)
             WHERE model = ?1 ORDER BY path, chunk_index",
        )
        .expect("prepare embedding query");
    stmt.query_map([model], |row| row.get(0))
        .and_then(Iterator::collect)
        .expect("read stored embeddings")
}

#[test]
fn embeddings_after_runs_without_them_equal_those_of_a_full_run() -> FriggResult<()> {
    const MODEL: &str = "text-embedding-3-small";
    const OTHER_MODEL: &str = "text-embedding-3-large";
    let db_path = temp_db_path("semantic-after-runs-without");
    let workspace_root = temp_workspace_root("semantic-after-runs-without");
    prepare_workspace(
        &workspace_root,
        &[
            ("docs/guide.md", "# Guide\n\nFirst.\n\n# Usage\n\nSecond.\n"),
            ("src/kept.rs", "pub fn kept() {}\n"),
            ("src/main.rs", "pub fn main_api() {}\n"),
            ("src/old/a.rs", "pub fn same() {}\n"),
            ("src/old/b.rs", "pub fn same() {}\n"),
        ],
    )?;
    let write = |path: &str, text: &str| {
        fs::write(workspace_root.join(path), text).expect("write source");
        index_repository_without_semantic(
            "repo-001",
            &workspace_root,
            &db_path,
            IndexMode::ChangedOnly,
        )
        .expect("index without embeddings");
    };
    let embed = |model: &str, expected: SemanticRefreshMode, step: &str| {
        let changed = IndexMode::ChangedOnly;
        let run = index_with_fixture_embeddings(&workspace_root, &db_path, changed, model)
            .expect("index with embeddings");
        assert_eq!(run.semantic_refresh_mode, expected, "{step}");
        let new_db_path = temp_db_path("semantic-of-the-same-files");
        index_with_fixture_embeddings(&workspace_root, &new_db_path, IndexMode::Full, model)
            .expect("index the same files anew");
        let stored = stored_embeddings(&db_path, model);
        assert!(!stored.is_empty());
        assert_eq!(stored, stored_embeddings(&new_db_path, model), "{step}");
        cleanup_db(&new_db_path);
        run.snapshot_id
    };
    let (delta, full) = (
        SemanticRefreshMode::IncrementalAdvance,
        SemanticRefreshMode::FullRebuildFromChangedOnly,
    );

    embed(MODEL, delta, "first index");
    write("src/main.rs", "pub fn edited_api() {}\n");
    embed(MODEL, delta, "edit");

    // So many runs that only the embeddings keep their own snapshot.
    for number in 0..DEFAULT_RETAINED_MANIFEST_SNAPSHOTS + 2 {
        write("src/added.rs", &format!("pub fn added_{number}() {{}}\n"));
    }
    fs::rename(
        workspace_root.join("src/old"),
        workspace_root.join("src/new"),
    )
    .map_err(FriggError::Io)?;
    write("docs/guide.md", "# Guide\n\nFirst.\n\n# Usage\n\nThird.\n");
    embed(MODEL, delta, "add, rename and edit in several runs");

    write("src/main.rs", "pub fn main_api() {}\n");
    fs::remove_file(workspace_root.join("src/added.rs")).map_err(FriggError::Io)?;
    write("src/new/a.rs", "pub fn other() {}\n");
    embed(OTHER_MODEL, full, "a model without embeddings");
    write("src/new/a.rs", "pub fn same() {}\n");
    let embedded = embed(MODEL, delta, "undo and delete, with the first model again");

    write("src/main.rs", "pub fn last_api() {}\n");
    let conn = rusqlite::Connection::open(&db_path).expect("open index database");
    let removed = conn.execute("DELETE FROM snapshot WHERE snapshot_id = ?1", [embedded]);
    assert_eq!(removed, Ok(1));
    embed(MODEL, full, "the embedded snapshot was removed");

    cleanup_workspace(&workspace_root);
    cleanup_db(&db_path);
    Ok(())
}

#[cfg(unix)]
#[test]
fn a_changed_file_that_cannot_be_read_is_embedded_later() -> FriggResult<()> {
    const MODEL: &str = "text-embedding-3-small";
    let db_path = temp_db_path("semantic-unreadable-for-a-while");
    let workspace_root = temp_workspace_root("semantic-unreadable-for-a-while");
    prepare_workspace(&workspace_root, &[("src/main.rs", "pub fn first() {}\n")])?;
    let embed =
        || index_with_fixture_embeddings(&workspace_root, &db_path, IndexMode::ChangedOnly, MODEL);
    embed()?;

    let file = workspace_root.join("src/main.rs");
    fs::write(&file, "pub fn second() {}\n").map_err(FriggError::Io)?;
    index_repository_without_semantic(
        "repo-001",
        &workspace_root,
        &db_path,
        IndexMode::ChangedOnly,
    )?;
    set_file_mode(&file, 0o000)?;
    // Some users, such as root, can read it anyway.
    if fs::read(&file).is_err() {
        let error = embed().expect_err("the file cannot be read").to_string();
        assert!(error.contains("src/main.rs"), "{error}");
    }
    set_file_mode(&file, 0o644)?;
    embed()?;
    let stored = stored_embeddings(&db_path, MODEL);
    assert!(
        matches!(&stored[..], [chunk] if chunk.contains("second")),
        "{stored:?}"
    );

    cleanup_workspace(&workspace_root);
    cleanup_db(&db_path);
    Ok(())
}
