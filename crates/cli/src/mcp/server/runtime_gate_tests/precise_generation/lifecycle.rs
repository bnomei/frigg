//! Ownership of pending edits across precise generation tasks, retries, and workspace detach.

use super::*;

#[test]
fn precise_generation_failed_summary_does_not_suppress_retry() {
    let workspace_root = temp_workspace_root("precise-failed-retry");
    fs::create_dir_all(workspace_root.join("src")).expect("failed to create source fixture");
    fs::write(
        workspace_root.join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n",
    )
    .expect("failed to write Cargo fixture");
    fs::write(workspace_root.join("src/lib.rs"), "pub fn alpha() {}\n")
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

    let _active = server
        .runtime_state
        .runtime_task_registry
        .write()
        .expect("runtime task registry should not be poisoned")
        .start_task(
            RuntimeTaskKind::PreciseGenerate,
            workspace.repository_id.clone(),
            "precise_generation",
            None,
        );

    let summary_with_status = |status: crate::mcp::types::WorkspacePreciseGenerationStatus| {
        crate::mcp::types::WorkspacePreciseGenerationSummary {
            status,
            generated_at_ms: 0,
            duration_ms: None,
            artifact_path: None,
            artifact_count: None,
            artifact_bytes: None,
            artifact_sample_paths: Vec::new(),
            failure_class: None,
            recommended_action: None,
            detail: None,
        }
    };

    server.scip_cache_workspace_precise_generation(
        &workspace.repository_id,
        "rust",
        summary_with_status(crate::mcp::types::WorkspacePreciseGenerationStatus::Succeeded),
    );
    let action = server.maybe_spawn_workspace_precise_generation(&workspace, &[], &[]);
    assert!(
        matches!(
            action,
            crate::mcp::types::WorkspacePreciseGenerationAction::SkippedNoWork
        ),
        "a succeeded summary with no changes should be SkippedNoWork, got {action:?}"
    );

    server.scip_cache_workspace_precise_generation(
        &workspace.repository_id,
        "rust",
        summary_with_status(crate::mcp::types::WorkspacePreciseGenerationStatus::MissingTool),
    );
    let action = server.maybe_spawn_workspace_precise_generation(&workspace, &[], &[]);
    assert!(
        !matches!(
            action,
            crate::mcp::types::WorkspacePreciseGenerationAction::SkippedNoWork
        ),
        "a failed/missing-tool summary must not suppress retry, got {action:?}"
    );

    let _ = fs::remove_dir_all(workspace_root);
}

#[test]
fn precise_generation_records_dirty_paths_when_skipped_for_active_task() {
    let workspace_root = temp_workspace_root("precise-skip-records-dirty");
    let bin_dir = temp_workspace_root("precise-skip-records-dirty-bin");
    fs::create_dir_all(workspace_root.join("src")).expect("failed to create source fixture");
    fs::create_dir_all(&bin_dir).expect("failed to create fake bin dir");
    fs::write(
        workspace_root.join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n",
    )
    .expect("failed to write Cargo fixture");
    fs::write(workspace_root.join("src/lib.rs"), "pub fn alpha() {}\n")
        .expect("failed to write source fixture");

    let _rust_analyzer = write_fake_precise_generator_script_with_body(
        &bin_dir,
        "rust-analyzer",
        r#"#!/bin/sh
if [ "${1:-}" = "--version" ] || [ "${1:-}" = "version" ]; then
  printf '%s\n' "rust-analyzer 1.85.0"
  exit 0
fi
printf '%s' "fake-scip-rust"
"#,
    );

    with_fake_precise_generator_path(&bin_dir, || {
        let server = FriggMcpServer::new(
            FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
                .expect("workspace root must produce valid config"),
        );
        let workspace = server
            .known_workspaces()
            .into_iter()
            .next()
            .expect("server should register workspace");

        let _active_task = server
            .runtime_state
            .runtime_task_registry
            .write()
            .expect("runtime task registry should not be poisoned")
            .start_task(
                RuntimeTaskKind::PreciseGenerate,
                workspace.repository_id.clone(),
                "precise_generation",
                Some("active task".to_owned()),
            );

        let action = server.maybe_spawn_workspace_precise_generation(
            &workspace,
            &[String::from("Cargo.toml")],
            &[String::from("old/dropped.rs")],
        );
        assert!(
            matches!(
                action,
                crate::mcp::types::WorkspacePreciseGenerationAction::SkippedActiveTask
            ),
            "expected SkippedActiveTask while a precise generation is in flight, got {action:?}"
        );

        let pending = server
            .take_pending_precise_dirty_paths(&workspace.repository_id)
            .expect("skipped dirty paths must be recorded for replay");
        assert_eq!(pending.0, vec!["Cargo.toml".to_owned()]);
        assert_eq!(pending.1, vec!["old/dropped.rs".to_owned()]);
        assert!(
            server
                .take_pending_precise_dirty_paths(&workspace.repository_id)
                .is_none()
        );
    });

    let _ = fs::remove_dir_all(workspace_root);
    let _ = fs::remove_dir_all(bin_dir);
}

#[test]
fn precise_generation_spawn_failure_returns_failed_and_preserves_detail() {
    let workspace_root = temp_workspace_root("precise-spawn-failure");
    let bin_dir = temp_workspace_root("precise-spawn-failure-bin");
    fs::create_dir_all(workspace_root.join(".git")).expect("failed to create git fixture");
    fs::create_dir_all(workspace_root.join("src")).expect("failed to create source fixture");
    fs::create_dir_all(&bin_dir).expect("failed to create fake bin dir");
    fs::write(
        workspace_root.join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n",
    )
    .expect("failed to write Cargo fixture");
    fs::write(workspace_root.join("src/lib.rs"), "pub fn alpha() {}\n")
        .expect("failed to write source fixture");

    let _rust_analyzer = write_fake_precise_generator_script_with_body(
        &bin_dir,
        "rust-analyzer",
        r#"#!/bin/sh
if [ "${1:-}" = "--version" ] || [ "${1:-}" = "version" ]; then
  printf '%s\n' "rust-analyzer 1.85.0"
  exit 0
fi
printf '%s' "fake-scip-rust"
"#,
    );

    with_fake_precise_generator_path(&bin_dir, || {
        let server = FriggMcpServer::new(
            FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
                .expect("workspace root must produce valid config"),
        );
        let workspace = server
            .known_workspaces()
            .into_iter()
            .next()
            .expect("server should register workspace");
        server.scip_cache_workspace_precise_generation(
            &workspace.repository_id,
            "rust",
            crate::mcp::types::WorkspacePreciseGenerationSummary {
                status: crate::mcp::types::WorkspacePreciseGenerationStatus::Succeeded,
                generated_at_ms: 0,
                duration_ms: None,
                artifact_path: None,
                artifact_count: None,
                artifact_bytes: None,
                artifact_sample_paths: Vec::new(),
                failure_class: None,
                recommended_action: None,
                detail: Some("stale successful generation".to_owned()),
            },
        );

        FriggMcpServer::force_next_precise_generation_thread_spawn_failure();
        let action = server.maybe_spawn_workspace_precise_generation(
            &workspace,
            &[String::from("Cargo.toml")],
            &[],
        );
        assert!(matches!(
            action,
            crate::mcp::types::WorkspacePreciseGenerationAction::Failed
        ));

        let tasks = server
            .runtime_state
            .runtime_task_registry
            .read()
            .expect("runtime task registry should not be poisoned")
            .recent_tasks();
        let task = tasks
            .iter()
            .find(|task| {
                task.kind == RuntimeTaskKind::PreciseGenerate
                    && task.repository_id == workspace.repository_id
            })
            .expect("failed spawn should leave a recent precise generation task");
        assert_eq!(task.status, RuntimeTaskStatus::Failed);
        assert!(
            task.detail
                .as_deref()
                .is_some_and(|detail| detail.contains("failed to spawn precise generation thread")),
            "failed task should preserve the spawn error detail, got {:?}",
            task.detail
        );

        let lifecycle = server.workspace_precise_lifecycle_summary(
            &workspace,
            action,
            &server.workspace_precise_summary_for_workspace(&workspace, Some(action)),
            false,
            false,
        );
        assert_eq!(
            lifecycle
                .last_generation
                .as_ref()
                .map(|summary| summary.status),
            Some(crate::mcp::types::WorkspacePreciseGenerationStatus::Succeeded),
            "fixture should retain a stale successful generation to prove the fresh action wins"
        );
        assert_eq!(
            lifecycle.phase,
            crate::mcp::types::WorkspacePreciseLifecyclePhase::Failed,
            "spawn failure should surface as failed lifecycle instead of not_started"
        );

        let pending = server
            .take_pending_precise_dirty_paths(&workspace.repository_id)
            .expect("spawn failure must re-queue dirty paths as pending for later drain");
        assert!(
            pending.0.iter().any(|path| path == "Cargo.toml"),
            "spawn-failure handoff should preserve the call's dirty paths, got {:?}",
            pending.0
        );
    });

    let _ = fs::remove_dir_all(workspace_root);
    let _ = fs::remove_dir_all(bin_dir);
}

#[test]
fn workspace_detach_clears_pending_precise_dirty_paths_after_last_adoption() {
    let workspace_root = temp_workspace_root("precise-detach-clears-pending");
    let bin_dir = temp_workspace_root("precise-detach-clears-pending-bin");
    fs::create_dir_all(workspace_root.join("src")).expect("failed to create source fixture");
    fs::create_dir_all(&bin_dir).expect("failed to create fake bin dir");
    fs::write(
        workspace_root.join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n",
    )
    .expect("failed to write Cargo fixture");
    fs::write(workspace_root.join("src/lib.rs"), "pub fn alpha() {}\n")
        .expect("failed to write source fixture");

    let _rust_analyzer = write_fake_precise_generator_script_with_body(
        &bin_dir,
        "rust-analyzer",
        r#"#!/bin/sh
if [ "${1:-}" = "--version" ] || [ "${1:-}" = "version" ]; then
  printf '%s\n' "rust-analyzer 1.85.0"
  exit 0
fi
printf '%s' "fake-scip-rust"
"#,
    );

    with_fake_precise_generator_path(&bin_dir, || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("test tokio runtime should build");
        runtime.block_on(async {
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
                .expect("test session should adopt workspace");
            let _active_task = RuntimeTaskGuard::start(
                Arc::clone(&server.runtime_state.runtime_task_registry),
                RuntimeTaskKind::PreciseGenerate,
                workspace.repository_id.clone(),
                "precise_generation",
                Some("active task".to_owned()),
            );

            let action = server.maybe_spawn_workspace_precise_generation(
                &workspace,
                &[String::from("Cargo.toml")],
                &[String::from("old/dropped.rs")],
            );
            assert!(
                matches!(
                    action,
                    crate::mcp::types::WorkspacePreciseGenerationAction::SkippedActiveTask
                ),
                "expected pending paths to be recorded behind active generation, got {action:?}"
            );
            assert!(
                server
                    .take_pending_precise_dirty_paths(&workspace.repository_id)
                    .is_some(),
                "pending paths should be present before detach"
            );
            server.maybe_spawn_workspace_precise_generation(
                &workspace,
                &[String::from("Cargo.toml")],
                &[String::from("old/dropped.rs")],
            );

            server
                .workspace_detach(Parameters(WorkspaceDetachParams {
                    repository_id: Some(workspace.repository_id.clone()),
                }))
                .await
                .expect("workspace_detach should detach the last session");

            assert!(
                server
                    .take_pending_precise_dirty_paths(&workspace.repository_id)
                    .is_none(),
                "detaching the last session should clear abandoned precise replay paths"
            );
        });
    });

    let _ = fs::remove_dir_all(workspace_root);
    let _ = fs::remove_dir_all(bin_dir);
}

#[test]
fn attach_finishes_when_precise_generation_thread_fails_to_start() {
    let workspace_root = temp_workspace_root("precise-attach-spawn-failure");
    let bin_dir = temp_workspace_root("precise-attach-spawn-failure-bin");
    fs::create_dir_all(workspace_root.join("src")).expect("failed to create source fixture");
    fs::create_dir_all(&bin_dir).expect("failed to create fake bin dir");
    fs::write(
        workspace_root.join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n",
    )
    .expect("failed to write Cargo fixture");
    fs::write(workspace_root.join("src/lib.rs"), "pub fn alpha() {}\n")
        .expect("failed to write source fixture");

    with_fake_precise_generator_path(&bin_dir, || {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("tokio runtime should build");
        let server = FriggMcpServer::new(
            FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
                .expect("workspace root must produce valid config"),
        );
        let workspace = server
            .known_workspaces()
            .into_iter()
            .next()
            .expect("server should register workspace");

        FriggMcpServer::force_next_precise_generation_thread_spawn_failure();
        runtime
            .block_on(
                server.workspace(Parameters(crate::mcp::types::WorkspaceParams {
                    path: Some(workspace_root.display().to_string()),
                    ..Default::default()
                })),
            )
            .expect("workspace should attach");

        let preparing = || {
            server
                .runtime_state
                .runtime_task_registry
                .read()
                .expect("runtime task registry should not be poisoned")
                .has_active_task_for_repository(
                    RuntimeTaskKind::WorkspaceIndex,
                    &workspace.repository_id,
                )
        };
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while preparing() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(25));
        }
        let stuck = preparing();
        // Dropping the runtime would wait for a stuck worker and hang the test instead of failing.
        runtime.shutdown_background();
        assert!(
            !stuck,
            "attach must not wait for a generation that never started"
        );
        assert!(
            server
                .take_pending_precise_dirty_paths(&workspace.repository_id)
                .is_some(),
            "the failed start should keep its dirty paths for the next generation"
        );
    });

    let _ = fs::remove_dir_all(workspace_root);
    let _ = fs::remove_dir_all(bin_dir);
}

#[test]
fn precise_generation_handoff_does_not_strand_pending_paths_after_finish() {
    let workspace_root = temp_workspace_root("precise-handoff-no-strand");
    let bin_dir = temp_workspace_root("precise-handoff-no-strand-bin");
    fs::create_dir_all(workspace_root.join("src")).expect("failed to create source fixture");
    fs::create_dir_all(&bin_dir).expect("failed to create fake bin dir");
    fs::write(
        workspace_root.join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n",
    )
    .expect("failed to write Cargo fixture");
    fs::write(workspace_root.join("src/lib.rs"), "pub fn alpha() {}\n")
        .expect("failed to write source fixture");

    let _rust_analyzer = write_fake_precise_generator_script_with_body(
        &bin_dir,
        "rust-analyzer",
        r#"#!/bin/sh
if [ "${1:-}" = "--version" ] || [ "${1:-}" = "version" ]; then
  printf '%s\n' "rust-analyzer 1.85.0"
  exit 0
fi
printf '%s' "fake-scip-rust"
"#,
    );

    with_fake_precise_generator_path(&bin_dir, || {
        let server = FriggMcpServer::new(
            FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
                .expect("workspace root must produce valid config"),
        );
        let workspace = server
            .known_workspaces()
            .into_iter()
            .next()
            .expect("server should register workspace");
        let active_task_id = server
            .runtime_state
            .runtime_task_registry
            .write()
            .expect("runtime task registry should not be poisoned")
            .start_task(
                RuntimeTaskKind::PreciseGenerate,
                workspace.repository_id.clone(),
                "precise_generation",
                Some("active task".to_owned()),
            );

        let server_for_thread = server.clone();
        let workspace_for_thread = workspace.clone();
        // Force the active task to finish before the competing request can queue its edits.
        let mut pending_guard = server
            .runtime_state
            .precise_generation_pending_dirty_paths
            .write()
            .expect("precise generation pending dirty paths should not be poisoned");
        let handle = std::thread::spawn(move || {
            server_for_thread.maybe_spawn_workspace_precise_generation(
                &workspace_for_thread,
                &[String::from("Cargo.toml")],
                &[String::from("old/dropped.rs")],
            )
        });

        server
            .runtime_state
            .runtime_task_registry
            .write()
            .expect("runtime task registry should not be poisoned")
            .finish_task(
                &active_task_id,
                RuntimeTaskStatus::Succeeded,
                Some("active task finished".to_owned()),
            );
        assert!(
            pending_guard.remove(&workspace.repository_id).is_none(),
            "finishing before the caller enters the handoff gate should find no pending paths"
        );
        drop(pending_guard);

        let action = handle
            .join()
            .expect("precise generation handoff caller should not panic");
        assert!(
            matches!(
                action,
                crate::mcp::types::WorkspacePreciseGenerationAction::Triggered
            ),
            "caller released after finish should start generation instead of stranding pending paths, got {action:?}"
        );
        assert!(
            server
                .take_pending_precise_dirty_paths(&workspace.repository_id)
                .is_none(),
            "no pending dirty paths should remain without an active generation owner"
        );

        let expected_artifact = workspace.root.join(".frigg/scip/rust.scip");
        for _ in 0..200 {
            if expected_artifact.is_file() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(
            expected_artifact.is_file(),
            "triggered precise generation should finish the fake artifact before cleanup"
        );
    });

    let _ = fs::remove_dir_all(workspace_root);
    let _ = fs::remove_dir_all(bin_dir);
}

#[test]
fn a_rust_index_that_began_early_is_reported_once() {
    let workspace_root = temp_workspace_root("early-rust-index");
    let bin_dir = temp_workspace_root("early-rust-index-bin");
    fs::create_dir_all(workspace_root.join("src")).expect("failed to create source fixture");
    for (path, contents) in [
        ("Cargo.toml", "[package]\nname = \"demo\"\n"),
        ("src/lib.rs", "pub fn run() {}\n"),
    ] {
        fs::write(workspace_root.join(path), contents).expect("failed to write fixture");
    }

    with_fake_precise_generator_path(&bin_dir, || {
        let server = FriggMcpServer::new(
            FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
                .expect("workspace root must produce valid config"),
        );
        let repository_id = &server.known_workspaces()[0].repository_id;
        let begin = || {
            let begun = server.begin_precise_generation(repository_id, &[], &[], None, 2);
            begun.expect("the generation should begin")
        };
        let finish = |begun: crate::mcp::PreciseGenerationRun| {
            let planned = begun.plan().generators.len();
            let run = server.finish_precise_generation(begun).generators;
            assert_eq!(planned, run.len());
            let summaries = run.into_iter().map(|item| item.summary);
            let results = summaries.map(|summary| (summary.status, summary.detail));
            results.collect::<Vec<_>>()
        };

        let begun = begin();
        let sources = workspace_root.join(".frigg/rust/index.sources");
        for _ in 0..400 {
            if sources.exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        assert!(sources.exists(), "nobody has to wait for it to be written");
        // The original run reads the source and manifest. A second run would report no work.
        let detail = Some("files=1 read=2 resolved=1".to_owned());
        let status = crate::mcp::types::WorkspacePreciseGenerationStatus::Succeeded;
        assert_eq!(finish(begun), [(status, detail)]);
        assert!(finish(begin()).is_empty());

        // External tools must wait until indexing finishes reading their output files.
        fs::remove_dir_all(workspace_root.join(".frigg")).expect("failed to remove the index");
        write_fake_precise_generator_script(&bin_dir, "rust-analyzer", "rust-analyzer 1", "scip");
        let begun = begin();
        std::thread::sleep(Duration::from_millis(200));
        assert!(!workspace_root.join(".frigg/scip/rust.scip").exists());
        let [(_, detail)] = <[_; 1]>::try_from(finish(begun)).expect("one generator should run");
        assert!(detail.is_some_and(|detail| detail.contains("version=rust-analyzer 1")));
        assert!(!workspace_root.join(".frigg/rust").exists());
    });

    let _ = fs::remove_dir_all(workspace_root);
    let _ = fs::remove_dir_all(bin_dir);
}
