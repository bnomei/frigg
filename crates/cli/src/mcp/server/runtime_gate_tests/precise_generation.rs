#![allow(clippy::panic)]

//! Regression tests for SCIP generation, timeouts, cache invalidation, and navigation coverage.

use super::*;
use crate::mcp::server::precise_graph::LOWER_LIMITS;
use crate::mcp::types::{
    FindDeclarationsParams, FindImplementationsParams, ImpactBundleParams, ResponseMode,
    SearchSymbolParams, WorkspaceParams,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[test]
fn workspace_index_health_reports_rust_precise_generation_with_positional_path() {
    let workspace_root = temp_workspace_root("precise-generator-health");
    let bin_dir = temp_workspace_root("precise-generator-health-bin");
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
if [ "${1:-}" != "scip" ] || [ -z "${2:-}" ]; then
  printf '%s\n' "missing positional workspace path" >&2
  exit 42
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

        let storage = FriggMcpServer::workspace_storage_summary(&workspace);
        let health = server.workspace_index_health_summary(&workspace, &storage);
        assert_eq!(health.precise_generators.len(), 1);
        let rust_generator = health
            .precise_generators
            .iter()
            .find(|generator| generator.language.as_deref() == Some("rust"))
            .expect("rust generator should be reported");
        assert!(
            rust_generator
                .tool
                .as_deref()
                .expect("rust generator should report a resolved tool")
                .ends_with("rust-analyzer"),
            "rust generator should report the resolved rust-analyzer tool"
        );
        assert_eq!(
            rust_generator
                .expected_output_path
                .as_deref()
                .expect("expected output path should be reported"),
            workspace
                .root
                .join(".frigg/scip/rust.scip")
                .display()
                .to_string()
        );

        server.maybe_spawn_workspace_precise_generation_for_paths(
            &workspace,
            &[String::from("Cargo.toml")],
            &[],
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
            "fake rust-analyzer should have written a cached SCIP artifact"
        );
        assert_eq!(
            fs::read_to_string(&expected_artifact).expect("artifact should be readable"),
            "fake-scip-rust"
        );

        let refreshed_health = server.workspace_index_health_summary(&workspace, &storage);
        let refreshed_rust_generator = refreshed_health
            .precise_generators
            .iter()
            .find(|generator| generator.language.as_deref() == Some("rust"))
            .expect("rust generator should still be reported");
        assert!(
            refreshed_rust_generator.last_generation.is_some(),
            "successful generation should be cached even if preflight availability varies by environment"
        );
    });

    let _ = fs::remove_dir_all(workspace_root);
    let _ = fs::remove_dir_all(bin_dir);
}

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
fn workspace_index_health_reports_php_precise_generation_prefers_repo_local_vendor_bin() {
    let workspace_root = temp_workspace_root("php-precise-generator-health");
    let bin_dir = temp_workspace_root("php-precise-generator-health-bin");
    fs::create_dir_all(workspace_root.join("vendor/bin"))
        .expect("failed to create vendor bin directory");
    fs::create_dir_all(workspace_root.join("vendor/davidrjenni/scip-php/src/Composer"))
        .expect("failed to create scip-php composer source directory");
    fs::create_dir_all(&bin_dir).expect("failed to create fake bin dir");
    fs::write(
        workspace_root.join("composer.json"),
        "{\n  \"name\": \"demo/demo\"\n}\n",
    )
    .expect("failed to write composer fixture");
    fs::write(workspace_root.join("composer.lock"), "{ }\n")
        .expect("failed to write composer lock fixture");
    fs::write(
        workspace_root.join("vendor/davidrjenni/scip-php/src/Composer/Composer.php"),
        r#"<?php
final class Composer
{
    public function __construct(string $projectRoot)
    {
        $scipPhpVendorDir = self::join(__DIR__, '..', '..', 'vendor');
        if (realpath($scipPhpVendorDir) === false) {
            throw new RuntimeException("Invalid scip-php vendor directory: {$scipPhpVendorDir}.");
        }
        $this->scipPhpVendorDir = realpath($scipPhpVendorDir);
    }
}
"#,
    )
    .expect("failed to write scip-php Composer fixture");

    let _path_scip_php = write_fake_precise_generator_script(
        &bin_dir,
        "scip-php",
        "scip-php 9.9.9",
        "wrong-scip-php",
    );
    let _local_scip_laravel = write_fake_precise_generator_script_with_body(
        &workspace_root.join("vendor/bin"),
        "scip-laravel",
        r#"#!/bin/sh
if [ "${1:-}" = "--version" ] || [ "${1:-}" = "version" ]; then
  printf '%s\n' "scip-laravel 1.0.0"
  exit 0
fi
printf '%s' "wrong-local-scip-laravel"
"#,
    );
    let _local_scip_php = write_fake_precise_generator_script_with_body(
        &workspace_root.join("vendor/bin"),
        "scip-php",
        r#"#!/bin/sh
if [ "${1:-}" = "--help" ] || [ "${1:-}" = "--version" ] || [ "${1:-}" = "version" ]; then
  printf '%s\n' "scip-php 1.0.0"
  exit 0
fi
composer_file="$(dirname "$0")/../davidrjenni/scip-php/src/Composer/Composer.php"
if ! grep -q "https://github.com/davidrjenni/scip-php/issues/235" "$composer_file"; then
  printf '%s\n' "missing FRIGG workaround comment" >&2
  exit 51
fi
if ! grep -q "projectRoot, 'vendor'" "$composer_file"; then
  printf '%s\n' "missing project vendor fallback" >&2
  exit 52
fi
printf '%s' "local-scip-php"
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

        let storage = FriggMcpServer::workspace_storage_summary(&workspace);
        let health = server.workspace_index_health_summary(&workspace, &storage);
        assert_eq!(health.precise_generators.len(), 1);
        let php_generator = health
            .precise_generators
            .iter()
            .find(|generator| generator.language.as_deref() == Some("php"))
            .expect("php generator should be reported");
        assert_eq!(php_generator.language.as_deref(), Some("php"));
        assert!(
            php_generator
                .tool
                .as_deref()
                .expect("php generator should report a resolved tool")
                .ends_with("vendor/bin/scip-php"),
            "repo-local vendor/bin/scip-php should be preferred in health reporting"
        );
        assert!(
            php_generator
                .repo_local_touch_risk
                .writes
                .iter()
                .any(|path| path.ends_with(".frigg/scip/php.scip")),
            "scorecard should report the repo-local PHP artifact write"
        );
        assert!(
            php_generator
                .repo_local_touch_risk
                .executes
                .iter()
                .any(|path| path.ends_with("vendor/bin/scip-php")),
            "scorecard should report the repo-local PHP generator execution"
        );
        assert!(
            php_generator
                .repo_local_touch_risk
                .may_patch
                .iter()
                .any(|path| path.ends_with(
                    "vendor/davidrjenni/scip-php/src/Composer/Composer.php"
                )),
            "scorecard should report the repo-local scip-php patch risk"
        );
        assert_eq!(
            php_generator
                .expected_output_path
                .as_deref()
                .expect("expected output path should be reported"),
            workspace
                .root
                .join(".frigg/scip/php.scip")
                .display()
                .to_string()
        );

        server.maybe_spawn_workspace_precise_generation_for_paths(
            &workspace,
            &[String::from("composer.lock")],
            &[],
        );

        let expected_artifact = workspace.root.join(".frigg/scip/php.scip");
        for _ in 0..200 {
            if expected_artifact.is_file() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(
            expected_artifact.is_file(),
            "repo-local vendor/bin/scip-php should have written a cached SCIP artifact"
        );
        assert_eq!(
            fs::read_to_string(&expected_artifact).expect("artifact should be readable"),
            "local-scip-php"
        );
        let patched_composer = fs::read_to_string(
            workspace_root.join("vendor/davidrjenni/scip-php/src/Composer/Composer.php"),
        )
        .expect("patched scip-php Composer source should be readable");
        assert!(
            patched_composer.contains("https://github.com/davidrjenni/scip-php/issues/235"),
            "patched Composer.php should include the upstream issue reference"
        );
        assert!(
            patched_composer.contains("self::join($projectRoot, 'vendor')"),
            "patched Composer.php should fall back to the project vendor directory"
        );

        let refreshed_health = server.workspace_index_health_summary(&workspace, &storage);
        let refreshed_php_generator = refreshed_health
            .precise_generators
            .iter()
            .find(|generator| generator.language.as_deref() == Some("php"))
            .expect("php generator should still be reported");
        assert_eq!(
            refreshed_php_generator.state,
            WorkspacePreciseGeneratorState::Available
        );
    });

    let _ = fs::remove_dir_all(workspace_root);
    let _ = fs::remove_dir_all(bin_dir);
}

#[test]
fn workspace_index_health_reports_php_precise_generation_prefers_laravel_vendor_bin() {
    let workspace_root = temp_workspace_root("laravel-precise-generator-health");
    let bin_dir = temp_workspace_root("laravel-precise-generator-health-bin");
    fs::create_dir_all(workspace_root.join("bootstrap"))
        .expect("failed to create bootstrap directory");
    fs::create_dir_all(workspace_root.join("vendor/bin"))
        .expect("failed to create vendor bin directory");
    fs::create_dir_all(workspace_root.join("vendor/davidrjenni/scip-php/src/Composer"))
        .expect("failed to create scip-php composer source directory");
    fs::create_dir_all(&bin_dir).expect("failed to create fake bin dir");
    fs::write(
        workspace_root.join("composer.json"),
        "{\n  \"name\": \"demo/demo\"\n}\n",
    )
    .expect("failed to write composer fixture");
    fs::write(workspace_root.join("composer.lock"), "{ }\n")
        .expect("failed to write composer lock fixture");
    fs::write(
        workspace_root.join("bootstrap/app.php"),
        "<?php\nreturn [];\n",
    )
    .expect("failed to write Laravel bootstrap fixture");
    fs::write(
        workspace_root.join("vendor/davidrjenni/scip-php/src/Composer/Composer.php"),
        r#"<?php
final class Composer
{
    public function __construct(string $projectRoot)
    {
        $scipPhpVendorDir = self::join(__DIR__, '..', '..', 'vendor');
        if (realpath($scipPhpVendorDir) === false) {
            throw new RuntimeException("Invalid scip-php vendor directory: {$scipPhpVendorDir}.");
        }
        $this->scipPhpVendorDir = realpath($scipPhpVendorDir);
    }
}
"#,
    )
    .expect("failed to write scip-php Composer fixture");

    let _path_scip_php = write_fake_precise_generator_script(
        &bin_dir,
        "scip-php",
        "scip-php 9.9.9",
        "wrong-scip-php",
    );
    let _local_scip_laravel = write_fake_precise_generator_script_with_body(
        &workspace_root.join("vendor/bin"),
        "scip-laravel",
        r#"#!/bin/sh
if [ "${1:-}" = "--version" ] || [ "${1:-}" = "version" ]; then
  printf '%s\n' "scip-laravel 1.0.0"
  exit 0
fi
printf '%s' "local-scip-laravel"
"#,
    );
    let _local_scip_php = write_fake_precise_generator_script_with_body(
        &workspace_root.join("vendor/bin"),
        "scip-php",
        r#"#!/bin/sh
if [ "${1:-}" = "--help" ] || [ "${1:-}" = "--version" ] || [ "${1:-}" = "version" ]; then
  printf '%s\n' "scip-php 1.0.0"
  exit 0
fi
composer_file="$(dirname "$0")/../davidrjenni/scip-php/src/Composer/Composer.php"
if ! grep -q "https://github.com/davidrjenni/scip-php/issues/235" "$composer_file"; then
  printf '%s\n' "missing FRIGG workaround comment" >&2
  exit 51
fi
if ! grep -q "projectRoot, 'vendor'" "$composer_file"; then
  printf '%s\n' "missing project vendor fallback" >&2
  exit 52
fi
printf '%s' "wrong-local-scip-php"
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

        let storage = FriggMcpServer::workspace_storage_summary(&workspace);
        let health = server.workspace_index_health_summary(&workspace, &storage);
        assert_eq!(health.precise_generators.len(), 1);
        let php_generator = health
            .precise_generators
            .iter()
            .find(|generator| generator.language.as_deref() == Some("php"))
            .expect("php generator should be reported");
        assert!(
            php_generator
                .tool
                .as_deref()
                .expect("php generator should report a resolved tool")
                .ends_with("vendor/bin/scip-laravel"),
            "Laravel workspaces should prefer repo-local vendor/bin/scip-laravel"
        );

        server.maybe_spawn_workspace_precise_generation_for_paths(
            &workspace,
            &[String::from("composer.lock")],
            &[],
        );

        let expected_artifact = workspace.root.join(".frigg/scip/php.scip");
        for _ in 0..200 {
            if expected_artifact.is_file() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(
            expected_artifact.is_file(),
            "repo-local vendor/bin/scip-laravel should have written a cached SCIP artifact"
        );
        assert_eq!(
            fs::read_to_string(&expected_artifact).expect("artifact should be readable"),
            "local-scip-laravel"
        );

        let refreshed_health = server.workspace_index_health_summary(&workspace, &storage);
        let refreshed_php_generator = refreshed_health
            .precise_generators
            .iter()
            .find(|generator| generator.language.as_deref() == Some("php"))
            .expect("php generator should still be reported");
        assert_eq!(
            refreshed_php_generator.state,
            WorkspacePreciseGeneratorState::Available
        );
        assert!(
            refreshed_php_generator
                .last_generation
                .as_ref()
                .expect("php generation should be cached")
                .detail
                .as_deref()
                .unwrap_or_default()
                .contains("scip-laravel"),
            "cached generation summary should reflect the Laravel tool"
        );
    });

    let _ = fs::remove_dir_all(workspace_root);
    let _ = fs::remove_dir_all(bin_dir);
}

#[test]
fn workspace_index_health_reports_go_precise_generation_uses_explicit_output_and_local_caches() {
    let workspace_root = temp_workspace_root("go-precise-generator-health");
    let bin_dir = temp_workspace_root("go-precise-generator-health-bin");
    fs::create_dir_all(&workspace_root).expect("failed to create go workspace root");
    fs::create_dir_all(&bin_dir).expect("failed to create fake bin dir");
    fs::write(
        workspace_root.join("go.mod"),
        "module example.com/demo\n\ngo 1.24.0\n",
    )
    .expect("failed to write go.mod fixture");
    fs::create_dir_all(workspace_root.join("cmd/demo"))
        .expect("failed to create go source fixture directory");
    fs::write(
        workspace_root.join("cmd/demo/main.go"),
        "package main\nfunc main() {}\n",
    )
    .expect("failed to write go source fixture");
    let stale_artifact = workspace_root.join(".frigg/scip/go.scip");
    fs::create_dir_all(
        stale_artifact
            .parent()
            .expect("artifact path should have a parent"),
    )
    .expect("failed to prepare stale artifact directory");
    fs::write(&stale_artifact, "stale-go-log").expect("failed to seed stale artifact");

    let _scip_go = write_fake_precise_generator_script_with_body(
        &bin_dir,
        "scip-go",
        r#"#!/bin/sh
if [ "${1:-}" = "--version" ] || [ "${1:-}" = "version" ]; then
  printf '%s\n' "scip-go 0.1.26"
  exit 0
fi
if [ "${1:-}" != "-q" ] || [ "${2:-}" != "-o" ] || [ -z "${3:-}" ]; then
  printf '%s\n' "missing quiet/output args" >&2
  exit 41
fi
if [ -z "${GOCACHE:-}" ] || [ -z "${GOMODCACHE:-}" ] || [ -z "${GOPATH:-}" ]; then
  printf '%s\n' "missing go cache env" >&2
  exit 42
fi
printf '%s\n' "Resolving module name"
printf '%s' "binary-go-scip" > "$3"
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

        server.maybe_spawn_workspace_precise_generation_for_paths(
            &workspace,
            &[String::from("go.mod")],
            &[],
        );

        for _ in 0..200 {
            let ready = fs::read(&stale_artifact)
                .map(|contents| contents == b"binary-go-scip")
                .unwrap_or(false);
            if ready {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }

        assert_eq!(
            fs::read(&stale_artifact).expect("artifact should be readable"),
            b"binary-go-scip"
        );

        let storage = FriggMcpServer::workspace_storage_summary(&workspace);
        let health = server.workspace_index_health_summary(&workspace, &storage);
        let go_generator = health
            .precise_generators
            .iter()
            .find(|generator| generator.language.as_deref() == Some("go"))
            .expect("go generator should be reported");
        let expected_tool = bin_dir.join("scip-go").display().to_string();
        assert_eq!(go_generator.tool.as_deref(), Some(expected_tool.as_str()));
        let generation = go_generator
            .last_generation
            .as_ref()
            .expect("go generation should be cached");
        assert_eq!(
            generation.status,
            crate::mcp::types::WorkspacePreciseGenerationStatus::Succeeded
        );
        assert_eq!(
            generation
                .artifact_path
                .as_deref()
                .expect("artifact path should be recorded"),
            fs::canonicalize(&stale_artifact)
                .expect("artifact path should canonicalize")
                .display()
                .to_string()
        );
    });
    let _ = fs::remove_dir_all(workspace_root);
    let _ = fs::remove_dir_all(bin_dir);
}

#[test]
fn workspace_index_health_reports_python_precise_generation_prefers_repo_local_node_bin() {
    let workspace_root = temp_workspace_root("python-precise-generator-health");
    let bin_dir = temp_workspace_root("python-precise-generator-health-bin");
    fs::create_dir_all(workspace_root.join("src")).expect("failed to create python src fixture");
    fs::create_dir_all(workspace_root.join("node_modules/.bin"))
        .expect("failed to create local node bin directory");
    fs::create_dir_all(&bin_dir).expect("failed to create fake bin dir");
    fs::write(
        workspace_root.join("pyproject.toml"),
        "[project]\nname = \"demo\"\n",
    )
    .expect("failed to write pyproject fixture");
    fs::write(
        workspace_root.join("src/app.py"),
        "def alpha():\n    return 1\n",
    )
    .expect("failed to write python source fixture");
    let stale_artifact = workspace_root.join(".frigg/scip/python.scip");
    fs::create_dir_all(
        stale_artifact
            .parent()
            .expect("artifact path should have a parent"),
    )
    .expect("failed to prepare stale python artifact directory");
    fs::write(&stale_artifact, "stale-python-scip").expect("failed to seed stale python artifact");

    let _global_scip_python = write_fake_precise_generator_script(
        &bin_dir,
        "scip-python",
        "scip-python 9.9.9",
        "wrong-python-scip",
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
        let expected_project_name = FriggMcpServer::derived_python_precise_project_name(&workspace);
        let _local_scip_python = write_fake_precise_generator_script_with_body(
            &workspace_root.join("node_modules/.bin"),
            "scip-python",
            &format!(
                r#"#!/bin/sh
if [ "${{1:-}}" = "--version" ] || [ "${{1:-}}" = "version" ]; then
  printf '%s\n' "scip-python 0.6.0"
  exit 0
fi
if [ "${{1:-}}" = "index" ] && [ "${{2:-}}" = "--help" ]; then
  printf '%s\n' "usage: scip-python index"
  exit 0
fi
if [ "${{1:-}}" != "index" ] || [ "${{2:-}}" != "--quiet" ] || [ "${{3:-}}" != "--project-name" ] || [ "${{4:-}}" != "{expected_project_name}" ] || [ "${{5:-}}" != "--output" ] || [ -z "${{6:-}}" ] || [ -n "${{7:-}}" ]; then
  printf '%s\n' "unexpected python args: $*" >&2
  exit 61
fi
printf '%s' "local-python-scip" > "${{6}}"
"#
            ),
        );

        let storage = FriggMcpServer::workspace_storage_summary(&workspace);
        let health = server.workspace_index_health_summary(&workspace, &storage);
        let python_generator = health
            .precise_generators
            .iter()
            .find(|generator| generator.language.as_deref() == Some("python"))
            .expect("python generator should be reported");
        assert!(
            python_generator
                .tool
                .as_deref()
                .expect("python generator should report a resolved tool")
                .ends_with("node_modules/.bin/scip-python"),
            "repo-local node_modules/.bin/scip-python should be preferred"
        );
        assert!(
            python_generator
                .repo_local_touch_risk
                .writes
                .iter()
                .any(|path| path.ends_with(".frigg/scip/python.scip")),
            "scorecard should report the repo-local precise artifact write"
        );
        assert!(
            python_generator
                .repo_local_touch_risk
                .executes
                .iter()
                .any(|path| path.ends_with("node_modules/.bin/scip-python")),
            "scorecard should report the repo-local generator execution"
        );
        assert!(
            python_generator.repo_local_touch_risk.may_patch.is_empty(),
            "python generation should not report a repo-local patch risk"
        );

        server.maybe_spawn_workspace_precise_generation_for_paths(
            &workspace,
            &[String::from("pyproject.toml")],
            &[],
        );

        for _ in 0..200 {
            let ready = fs::read(&stale_artifact)
                .map(|contents| contents == b"local-python-scip")
                .unwrap_or(false);
            if ready {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }

        assert_eq!(
            fs::read(&stale_artifact).expect("python artifact should be readable"),
            b"local-python-scip"
        );

        let refreshed_health = server.workspace_index_health_summary(&workspace, &storage);
        let refreshed_python_generator = refreshed_health
            .precise_generators
            .iter()
            .find(|generator| generator.language.as_deref() == Some("python"))
            .expect("python generator should still be reported");
        let generation = refreshed_python_generator
            .last_generation
            .as_ref()
            .expect("python generation should be cached");
        assert_eq!(
            generation.status,
            crate::mcp::types::WorkspacePreciseGenerationStatus::Succeeded
        );
        let expected_artifact_path = fs::canonicalize(&stale_artifact)
            .expect("python artifact path should canonicalize")
            .display()
            .to_string();
        assert_eq!(
            generation.artifact_path.as_deref(),
            Some(expected_artifact_path.as_str())
        );
        assert!(generation.duration_ms.is_some());
        assert_eq!(generation.artifact_count, Some(1));
        assert_eq!(
            generation.artifact_bytes,
            Some("local-python-scip".len() as u64)
        );
        assert!(generation.artifact_sample_paths.is_empty());
    });

    let _ = fs::remove_dir_all(workspace_root);
    let _ = fs::remove_dir_all(bin_dir);
}

#[test]
fn workspace_index_health_reports_python_precise_generation_keeps_monolith_on_large_output() {
    let workspace_root = temp_workspace_root("python-precise-generator-monolith");
    let bin_dir = temp_workspace_root("python-precise-generator-monolith-bin");
    fs::create_dir_all(workspace_root.join("src/pkg_a"))
        .expect("failed to create python pkg_a fixture");
    fs::create_dir_all(workspace_root.join("src/pkg_b"))
        .expect("failed to create python pkg_b fixture");
    fs::create_dir_all(workspace_root.join("node_modules/.bin"))
        .expect("failed to create local node bin directory");
    fs::create_dir_all(&bin_dir).expect("failed to create fake bin dir");
    fs::write(
        workspace_root.join("pyproject.toml"),
        "[project]\nname = \"demo\"\n",
    )
    .expect("failed to write pyproject fixture");
    fs::write(
        workspace_root.join("src/pkg_a/app.py"),
        "def alpha():\n    return 1\n",
    )
    .expect("failed to write python source fixture");
    fs::write(
        workspace_root.join("src/pkg_b/app.py"),
        "def beta():\n    return 2\n",
    )
    .expect("failed to write python source fixture");
    let stale_artifact = workspace_root.join(".frigg/scip/python.scip");
    fs::create_dir_all(
        stale_artifact
            .parent()
            .expect("artifact path should have a parent"),
    )
    .expect("failed to prepare stale python artifact directory");
    fs::write(&stale_artifact, "stale-python-scip").expect("failed to seed stale python artifact");

    let _global_scip_python = write_fake_precise_generator_script(
        &bin_dir,
        "scip-python",
        "scip-python 9.9.9",
        "wrong-python-scip",
    );

    with_fake_precise_generator_path(&bin_dir, || {
        let mut config = FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
            .expect("workspace root must produce valid config");
        config.max_file_bytes = 1;
        let server = FriggMcpServer::new(config);
        let workspace = server
            .known_workspaces()
            .into_iter()
            .next()
            .expect("server should register workspace");
        let expected_project_name = FriggMcpServer::derived_python_precise_project_name(&workspace);
        let _local_scip_python = write_fake_precise_generator_script_with_body(
            &workspace_root.join("node_modules/.bin"),
            "scip-python",
            &format!(
                r#"#!/bin/sh
if [ "${{1:-}}" = "--version" ] || [ "${{1:-}}" = "version" ]; then
  printf '%s\n' "scip-python 0.6.6"
  exit 0
fi
if [ "${{1:-}}" = "index" ] && [ "${{2:-}}" = "--help" ]; then
  printf '%s\n' "usage: scip-python index"
  exit 0
fi
if [ "${{1:-}}" != "index" ] || [ "${{2:-}}" != "--quiet" ] || [ "${{3:-}}" != "--project-name" ] || [ "${{4:-}}" != "{expected_project_name}" ] || [ "${{5:-}}" != "--output" ] || [ -z "${{6:-}}" ] || [ -n "${{7:-}}" ]; then
  printf '%s\n' "unexpected python args: $*" >&2
  exit 71
fi
printf '%s' "0123456789" > "${{6}}"
"#
            ),
        );

        server.maybe_spawn_workspace_precise_generation_for_paths(
            &workspace,
            &[String::from("pyproject.toml")],
            &[],
        );

        let scip_dir = workspace.root.join(".frigg/scip");
        for _ in 0..200 {
            let ready = fs::read(&stale_artifact)
                .map(|contents| contents == b"0123456789")
                .unwrap_or(false);
            if ready {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }

        assert!(
            stale_artifact.is_file(),
            "python precise generation should keep publishing a monolithic python.scip artifact"
        );
        assert_eq!(
            fs::read(&stale_artifact).expect("python artifact should be readable"),
            b"0123456789"
        );
        assert!(
            fs::read_dir(&scip_dir)
                .expect("scip directory should exist")
                .filter_map(Result::ok)
                .map(|entry| entry.path())
                .all(|path| {
                    path.file_name()
                        .and_then(|name| name.to_str())
                        .is_none_or(|name| !name.starts_with("python--"))
                }),
            "python precise generation should not publish shard artifacts"
        );

        let storage = FriggMcpServer::workspace_storage_summary(&workspace);
        let refreshed_health = server.workspace_index_health_summary(&workspace, &storage);
        let refreshed_python_generator = refreshed_health
            .precise_generators
            .iter()
            .find(|generator| generator.language.as_deref() == Some("python"))
            .expect("python generator should still be reported");
        let generation = refreshed_python_generator
            .last_generation
            .as_ref()
            .expect("python generation should be cached");
        assert_eq!(
            generation.status,
            crate::mcp::types::WorkspacePreciseGenerationStatus::Succeeded
        );
        let expected_artifact_path = fs::canonicalize(&stale_artifact)
            .expect("python artifact path should canonicalize")
            .display()
            .to_string();
        assert_eq!(
            generation.artifact_path.as_deref(),
            Some(expected_artifact_path.as_str())
        );
        assert!(generation.duration_ms.is_some());
        assert_eq!(generation.artifact_count, Some(1));
        assert_eq!(generation.artifact_bytes, Some(10));
        assert!(
            generation.artifact_sample_paths.is_empty(),
            "monolithic python generation should not report shard samples"
        );
    });

    let _ = fs::remove_dir_all(workspace_root);
    let _ = fs::remove_dir_all(bin_dir);
}

#[test]
fn workspace_index_health_reports_python_precise_generation_cleans_up_stale_shards() {
    let workspace_root = temp_workspace_root("python-precise-generator-cleans-stale-shards");
    let bin_dir = temp_workspace_root("python-precise-generator-cleans-stale-shards-bin");
    fs::create_dir_all(workspace_root.join("src/pkg_a"))
        .expect("failed to create python pkg_a fixture");
    fs::create_dir_all(workspace_root.join("src/pkg_b"))
        .expect("failed to create python pkg_b fixture");
    fs::create_dir_all(workspace_root.join("node_modules/.bin"))
        .expect("failed to create local node bin directory");
    fs::create_dir_all(&bin_dir).expect("failed to create fake bin dir");
    fs::write(
        workspace_root.join("pyproject.toml"),
        "[project]\nname = \"demo\"\n",
    )
    .expect("failed to write pyproject fixture");
    fs::write(
        workspace_root.join("src/pkg_a/app.py"),
        "def alpha():\n    return 1\n",
    )
    .expect("failed to write python source fixture");
    fs::write(
        workspace_root.join("src/pkg_b/app.py"),
        "def beta():\n    return 2\n",
    )
    .expect("failed to write python source fixture");
    let scip_dir = workspace_root.join(".frigg/scip");
    fs::create_dir_all(&scip_dir).expect("failed to prepare stale python artifact directory");
    let stale_shard_a = scip_dir.join("python--seed-a.scip");
    let stale_shard_b = scip_dir.join("python--seed-b.scip");
    fs::write(&stale_shard_a, "stale-a").expect("failed to seed stale python shard");
    fs::write(&stale_shard_b, "stale-b").expect("failed to seed stale python shard");

    let _global_scip_python = write_fake_precise_generator_script(
        &bin_dir,
        "scip-python",
        "scip-python 9.9.9",
        "wrong-python-scip",
    );

    with_fake_precise_generator_path(&bin_dir, || {
        let mut config = FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
            .expect("workspace root must produce valid config");
        config.max_file_bytes = 20;
        let server = FriggMcpServer::new(config);
        let workspace = server
            .known_workspaces()
            .into_iter()
            .next()
            .expect("server should register workspace");
        let expected_project_name = FriggMcpServer::derived_python_precise_project_name(&workspace);
        let _local_scip_python = write_fake_precise_generator_script_with_body(
            &workspace_root.join("node_modules/.bin"),
            "scip-python",
            &format!(
                r#"#!/bin/sh
if [ "${{1:-}}" = "--version" ] || [ "${{1:-}}" = "version" ]; then
  printf '%s\n' "scip-python 0.6.6"
  exit 0
fi
if [ "${{1:-}}" = "index" ] && [ "${{2:-}}" = "--help" ]; then
  printf '%s\n' "usage: scip-python index"
  exit 0
fi
if [ "${{1:-}}" != "index" ] || [ "${{2:-}}" != "--quiet" ] || [ "${{3:-}}" != "--project-name" ] || [ "${{4:-}}" != "{expected_project_name}" ] || [ "${{5:-}}" != "--output" ] || [ -z "${{6:-}}" ] || [ -n "${{7:-}}" ]; then
  printf '%s\n' "unexpected python args: $*" >&2
  exit 81
fi
printf '%s' "root" > "${{6}}"
"#
            ),
        );

        server.maybe_spawn_workspace_precise_generation_for_paths(
            &workspace,
            &[String::from("pyproject.toml")],
            &[],
        );

        for _ in 0..200 {
            if workspace.root.join(".frigg/scip/python.scip").is_file()
                && !stale_shard_a.exists()
                && !stale_shard_b.exists()
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }

        assert!(
            workspace.root.join(".frigg/scip/python.scip").is_file(),
            "python regeneration should publish a monolithic python.scip artifact"
        );
        assert!(
            !stale_shard_a.exists() && !stale_shard_b.exists(),
            "stale shard artifacts should be removed during regeneration"
        );

        let storage = FriggMcpServer::workspace_storage_summary(&workspace);
        let refreshed_health = server.workspace_index_health_summary(&workspace, &storage);
        let refreshed_python_generator = refreshed_health
            .precise_generators
            .iter()
            .find(|generator| generator.language.as_deref() == Some("python"))
            .expect("python generator should still be reported");
        let generation = refreshed_python_generator
            .last_generation
            .as_ref()
            .expect("python generation should be cached");
        assert_eq!(
            generation.status,
            crate::mcp::types::WorkspacePreciseGenerationStatus::Succeeded
        );
        assert!(generation.duration_ms.is_some());
        assert_eq!(generation.artifact_count, Some(1));
        assert_eq!(generation.artifact_bytes, Some("root".len() as u64));
        assert_eq!(generation.artifact_sample_paths.len(), 0);
        let expected_artifact_path =
            fs::canonicalize(workspace.root.join(".frigg/scip/python.scip"))
                .expect("python artifact path should canonicalize")
                .display()
                .to_string();
        assert!(
            generation.artifact_path.as_deref() == Some(expected_artifact_path.as_str()),
            "python regeneration should report the monolithic artifact path"
        );
    });

    let _ = fs::remove_dir_all(workspace_root);
    let _ = fs::remove_dir_all(bin_dir);
}

#[test]
fn workspace_index_health_reports_python_precise_generation_without_a_tool_for_source_only_workspace()
 {
    let workspace_root = temp_workspace_root("python-precise-generator-missing-tool");
    let bin_dir = temp_workspace_root("python-precise-generator-missing-tool-bin");
    fs::create_dir_all(workspace_root.join("src")).expect("failed to create python src fixture");
    fs::create_dir_all(&bin_dir).expect("failed to create fake bin dir");
    fs::write(
        workspace_root.join("src/app.py"),
        "def alpha():\n    return 1\n",
    )
    .expect("failed to write python source fixture");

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
        let storage = FriggMcpServer::workspace_storage_summary(&workspace);
        let health = server.workspace_index_health_summary(&workspace, &storage);
        let python_generator = health
            .precise_generators
            .iter()
            .find(|generator| generator.language.as_deref() == Some("python"))
            .expect("python source fallback should report a generator entry");
        assert_eq!(
            python_generator.state,
            WorkspacePreciseGeneratorState::Available
        );
        assert_eq!(python_generator.tool.as_deref(), Some("frigg"));
        let expected_output_path = workspace.root.join(".frigg/scip/python.scip");
        let expected_output_path = expected_output_path.display().to_string();
        assert_eq!(
            python_generator.expected_output_path.as_deref(),
            Some(expected_output_path.as_str())
        );
    });

    let _ = fs::remove_dir_all(workspace_root);
    let _ = fs::remove_dir_all(bin_dir);
}

#[test]
fn workspace_index_health_ignores_python_generator_for_nested_target_output_only() {
    let workspace_root = temp_workspace_root("python-precise-generator-nested-target-only");
    fs::create_dir_all(workspace_root.join("src/main/java"))
        .expect("failed to create java source fixture");
    fs::create_dir_all(workspace_root.join("codec-native-quic/target/boringssl-source/util"))
        .expect("failed to create nested target fixture");
    fs::write(
        workspace_root.join("pom.xml"),
        "<project><modelVersion>4.0.0</modelVersion></project>\n",
    )
    .expect("failed to write maven fixture");
    fs::write(
        workspace_root.join("src/main/java/App.java"),
        "final class App {}\n",
    )
    .expect("failed to write java source fixture");
    fs::write(
        workspace_root
            .join("codec-native-quic/target/boringssl-source/util/generate_build_files.py"),
        "print('generated')\n",
    )
    .expect("failed to write nested target python fixture");

    let server = FriggMcpServer::new(
        FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
            .expect("workspace root must produce valid config"),
    );
    let workspace = server
        .known_workspaces()
        .into_iter()
        .next()
        .expect("server should register workspace");
    let storage = FriggMcpServer::workspace_storage_summary(&workspace);
    let health = server.workspace_index_health_summary(&workspace, &storage);
    assert!(
        health
            .precise_generators
            .iter()
            .filter(|generator| generator.language.as_deref() == Some("python"))
            .all(|generator| generator.tool.as_deref() == Some("frigg")),
        "nested target output should not make a non-Python workspace need scip-python"
    );

    let _ = fs::remove_dir_all(workspace_root);
}

#[test]
fn workspace_index_health_reports_python_precise_generation_classifies_env_failures() {
    let workspace_root = temp_workspace_root("python-precise-generator-env-failure");
    let bin_dir = temp_workspace_root("python-precise-generator-env-failure-bin");
    fs::create_dir_all(workspace_root.join("src")).expect("failed to create python src fixture");
    fs::create_dir_all(workspace_root.join("node_modules/.bin"))
        .expect("failed to create local node bin directory");
    fs::create_dir_all(&bin_dir).expect("failed to create fake bin dir");
    fs::write(
        workspace_root.join("pyproject.toml"),
        "[project]\nname = \"demo\"\n",
    )
    .expect("failed to write pyproject fixture");
    fs::write(
        workspace_root.join("src/app.py"),
        "def alpha():\n    return 1\n",
    )
    .expect("failed to write python source fixture");

    let _global_scip_python = write_fake_precise_generator_script(
        &bin_dir,
        "scip-python",
        "scip-python 9.9.9",
        "wrong-python-scip",
    );

    let _local_scip_python = write_fake_precise_generator_script_with_body(
        &workspace_root.join("node_modules/.bin"),
        "scip-python",
        r#"#!/bin/sh
if [ "${1:-}" = "--version" ] || [ "${1:-}" = "version" ]; then
  printf '%s\n' "scip-python 0.6.0"
  exit 0
fi
if [ "${1:-}" = "index" ] && [ "${2:-}" = "--help" ]; then
  printf '%s\n' "usage: scip-python index"
  exit 0
fi
printf '%s\n' "No module named pip" >&2
exit 63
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
        let storage = FriggMcpServer::workspace_storage_summary(&workspace);

        server.maybe_spawn_workspace_precise_generation_for_paths(
            &workspace,
            &[String::from("src/app.py")],
            &[],
        );

        let generation = (0..200).find_map(|attempt| {
            if attempt > 0 {
                std::thread::sleep(Duration::from_millis(50));
            }
            let health = server.workspace_index_health_summary(&workspace, &storage);
            let python_generator = health
                .precise_generators
                .iter()
                .find(|generator| generator.language.as_deref() == Some("python"))?;
            let generation = python_generator.last_generation.clone()?;
            (generation.status == crate::mcp::types::WorkspacePreciseGenerationStatus::Failed)
                .then_some(generation)
        });

        let generation = generation.expect("python failure summary should be cached");
        assert_eq!(
            generation.failure_class,
            Some(crate::mcp::types::WorkspacePreciseFailureClass::ToolEnvFailure)
        );
        assert_eq!(
            generation.recommended_action,
            Some(crate::mcp::types::WorkspaceRecommendedAction::CheckEnvironment)
        );
        assert!(generation.duration_ms.is_some());
        assert_eq!(generation.artifact_bytes, None);
    });

    let _ = fs::remove_dir_all(workspace_root);
    let _ = fs::remove_dir_all(bin_dir);
}

#[test]
fn workspace_index_health_reports_kotlin_precise_generation_for_gradle_workspaces() {
    let workspace_root = temp_workspace_root("kotlin-precise-generator-health");
    let bin_dir = temp_workspace_root("kotlin-precise-generator-health-bin");
    fs::create_dir_all(workspace_root.join("src/main/kotlin"))
        .expect("failed to create kotlin source fixture directory");
    fs::create_dir_all(&bin_dir).expect("failed to create fake bin dir");
    fs::write(
        workspace_root.join("settings.gradle.kts"),
        "rootProject.name = \"demo\"\n",
    )
    .expect("failed to write settings.gradle.kts fixture");
    fs::write(
        workspace_root.join("build.gradle.kts"),
        "plugins { kotlin(\"jvm\") version \"2.2.20\" }\n",
    )
    .expect("failed to write build.gradle.kts fixture");
    fs::write(workspace_root.join("src/main/kotlin/App.kt"), "class App\n")
        .expect("failed to write kotlin source fixture");
    let stale_artifact = workspace_root.join(".frigg/scip/kotlin.scip");
    fs::create_dir_all(
        stale_artifact
            .parent()
            .expect("artifact path should have a parent"),
    )
    .expect("failed to prepare stale kotlin artifact directory");
    fs::write(&stale_artifact, "stale-kotlin-scip").expect("failed to seed stale kotlin artifact");

    let _scip_java = write_fake_precise_generator_script_with_body(
        &bin_dir,
        "scip-java",
        r#"#!/bin/sh
if [ "${1:-}" = "--version" ] || [ "${1:-}" = "version" ] || [ "${1:-}" = "--help" ]; then
  printf '%s\n' "scip-java 0.11.2"
  exit 0
fi
if [ "${1:-}" != "index" ]; then
  printf '%s\n' "unexpected kotlin args: $*" >&2
  exit 71
fi
printf '%s' "kotlin-scip" > index.scip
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
        let storage = FriggMcpServer::workspace_storage_summary(&workspace);
        let health = server.workspace_index_health_summary(&workspace, &storage);
        let kotlin_generator = health
            .precise_generators
            .iter()
            .find(|generator| generator.language.as_deref() == Some("kotlin"))
            .expect("kotlin generator should be reported");
        let expected_output_path = workspace.root.join(".frigg/scip/kotlin.scip");
        let expected_output_path = expected_output_path.display().to_string();
        assert_eq!(
            kotlin_generator.expected_output_path.as_deref(),
            Some(expected_output_path.as_str())
        );

        server.maybe_spawn_workspace_precise_generation_for_paths(
            &workspace,
            &[String::from("build.gradle.kts")],
            &[],
        );

        for _ in 0..200 {
            let ready = fs::read(&stale_artifact)
                .map(|contents| contents == b"kotlin-scip")
                .unwrap_or(false);
            if ready {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }

        assert_eq!(
            fs::read(&stale_artifact).expect("kotlin artifact should be readable"),
            b"kotlin-scip"
        );

        let refreshed_health = server.workspace_index_health_summary(&workspace, &storage);
        let refreshed_kotlin_generator = refreshed_health
            .precise_generators
            .iter()
            .find(|generator| generator.language.as_deref() == Some("kotlin"))
            .expect("kotlin generator should still be reported");
        let generation = refreshed_kotlin_generator
            .last_generation
            .as_ref()
            .expect("kotlin generation should be cached");
        assert_eq!(
            generation.status,
            crate::mcp::types::WorkspacePreciseGenerationStatus::Succeeded
        );
    });

    let _ = fs::remove_dir_all(workspace_root);
    let _ = fs::remove_dir_all(bin_dir);
}

#[test]
fn java_without_kotlin_uses_frigg_even_with_scip_java_installed() {
    let root = temp_workspace_root("java-with-scip-java");
    fs::write(root.join("build.gradle"), "plugins { id 'java' }\n").expect("manifest");
    fs::write(
        root.join("App.java"),
        "class App { void run(Worker w) {\nw.work();\n} }\n\
         class Worker { void work() {} }\nclass Other { void work() {} }\n",
    )
    .expect("source");
    write_fake_precise_generator_script_with_body(
        &root,
        "scip-java",
        "#!/bin/sh\nif [ \"$1\" = --version ]; then echo 'scip-java 0.11.2'; else exit 71; fi\n",
    );
    let server = FriggMcpServer::new(
        FriggConfig::from_workspace_roots(vec![root.clone()]).expect("valid config"),
    );
    let workspace = server.known_workspaces().remove(0);
    server.adopt_workspace(&workspace, true).expect("workspace");
    let run = with_fake_precise_generator_path(&root, || {
        generate_for_command_line(&server, &workspace.repository_id, &[])
    });
    assert_eq!(run.generators.len(), 1);
    assert_eq!(run.generators[0].generator_id, "kotlin");
    assert!(root.join(".frigg/jvm/index.scip").is_file());

    let runtime = tokio::runtime::Runtime::new().expect("runtime");
    let definition = || {
        let params = GoToDefinitionParams {
            path: Some("App.java".to_owned()),
            line: Some(2),
            column: Some(3),
            ..Default::default()
        };
        let response = runtime.block_on(server.go_to_definition(Parameters(params)));
        let matches = response.expect("definition").0.matches;
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].precision.as_deref(), Some("precise"));
        matches[0].line
    };
    assert_eq!(definition(), 4);

    // A different definition line distinguishes the manual Java index from the shared JVM index.
    let symbol = "other java demo . Other#work().";
    let manual = json!({"documents": [{
        "relative_path": "App.java",
        "occurrences": [
            {"symbol": symbol, "range": [1, 2, 6]},
            {"symbol": symbol, "range": [4, 19, 23], "symbol_roles": 1},
        ],
        "symbols": [{"symbol": symbol, "display_name": "work"}],
    }]});
    let indexes = root.join(".frigg/scip");
    fs::create_dir_all(&indexes).expect("index directory");
    fs::write(indexes.join("manual.json"), manual.to_string()).expect("manual index");
    let run = with_fake_precise_generator_path(&root, || {
        generate_for_command_line(&server, &workspace.repository_id, &["App.java".to_owned()])
    });
    assert!(run.generators.is_empty());
    assert_eq!(definition(), 5);
    let _ = fs::remove_dir_all(root);
}

#[test]
fn workspace_index_health_omits_kotlin_generator_without_gradle_source_pairing() {
    let workspace_root = temp_workspace_root("kotlin-precise-generator-not-applicable");
    fs::create_dir_all(&workspace_root).expect("failed to create kotlin workspace root");
    // Use Groovy to keep the fixture free of Kotlin sources.
    fs::write(
        workspace_root.join("build.gradle"),
        "plugins { id \"org.jetbrains.kotlin.jvm\" version \"2.2.20\" }\n",
    )
    .expect("failed to write build.gradle fixture");

    let server = FriggMcpServer::new(
        FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
            .expect("workspace root must produce valid config"),
    );
    let workspace = server
        .known_workspaces()
        .into_iter()
        .next()
        .expect("server should register workspace");
    let storage = FriggMcpServer::workspace_storage_summary(&workspace);
    let health = server.workspace_index_health_summary(&workspace, &storage);
    assert!(
        health
            .precise_generators
            .iter()
            .all(|generator| generator.language.as_deref() != Some("kotlin")),
        "kotlin precise generation should stay unavailable without Kotlin source files"
    );

    let _ = fs::remove_dir_all(workspace_root);
}

#[test]
fn workspace_index_health_reports_kotlin_precise_generation_classifies_env_failures() {
    let workspace_root = temp_workspace_root("kotlin-precise-generator-env-failure");
    let bin_dir = temp_workspace_root("kotlin-precise-generator-env-failure-bin");
    fs::create_dir_all(workspace_root.join("src/main/kotlin"))
        .expect("failed to create kotlin source fixture directory");
    fs::create_dir_all(&bin_dir).expect("failed to create fake bin dir");
    fs::write(
        workspace_root.join("settings.gradle.kts"),
        "rootProject.name = \"demo\"\n",
    )
    .expect("failed to write settings.gradle.kts fixture");
    fs::write(
        workspace_root.join("build.gradle.kts"),
        "plugins { kotlin(\"jvm\") version \"2.2.20\" }\n",
    )
    .expect("failed to write build.gradle.kts fixture");
    fs::write(workspace_root.join("src/main/kotlin/App.kt"), "class App\n")
        .expect("failed to write kotlin source fixture");

    let _scip_java = write_fake_precise_generator_script_with_body(
        &bin_dir,
        "scip-java",
        r#"#!/bin/sh
if [ "${1:-}" = "--version" ] || [ "${1:-}" = "version" ] || [ "${1:-}" = "--help" ]; then
  printf '%s\n' "scip-java 0.11.2"
  exit 0
fi
printf '%s\n' "Unable to locate a Java Runtime." >&2
exit 73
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
        let storage = FriggMcpServer::workspace_storage_summary(&workspace);

        server.maybe_spawn_workspace_precise_generation_for_paths(
            &workspace,
            &[String::from("src/main/kotlin/App.kt")],
            &[],
        );

        let generation = (0..200).find_map(|attempt| {
            if attempt > 0 {
                std::thread::sleep(Duration::from_millis(50));
            }
            let health = server.workspace_index_health_summary(&workspace, &storage);
            let kotlin_generator = health
                .precise_generators
                .iter()
                .find(|generator| generator.language.as_deref() == Some("kotlin"))?;
            let generation = kotlin_generator.last_generation.clone()?;
            (generation.status == crate::mcp::types::WorkspacePreciseGenerationStatus::Failed)
                .then_some(generation)
        });

        let generation = generation.expect("kotlin failure summary should be cached");
        assert_eq!(
            generation.failure_class,
            Some(crate::mcp::types::WorkspacePreciseFailureClass::ToolEnvFailure)
        );
        assert_eq!(
            generation.recommended_action,
            Some(crate::mcp::types::WorkspaceRecommendedAction::CheckEnvironment)
        );
    });

    let _ = fs::remove_dir_all(workspace_root);
    let _ = fs::remove_dir_all(bin_dir);
}

#[test]
fn precise_artifact_discovery_is_scoped_to_runtime_scip_directory() {
    let workspace_root = PathBuf::from("/tmp/frigg-runtime-scip-scope");
    let directories = FriggMcpServer::scip_candidate_directories(&workspace_root);

    assert_eq!(directories, [workspace_root.join(".frigg/scip")]);
}

#[test]
fn precise_artifact_discovery_includes_json_and_scip_files() {
    let workspace_root = temp_workspace_root("scip-discovery-extensions");
    let scip_root = workspace_root.join(".frigg/scip");
    fs::create_dir_all(&scip_root).expect("failed to create scip fixture directory");
    fs::write(scip_root.join("a.json"), "{}").expect("failed to write json fixture");
    fs::write(scip_root.join("b.scip"), [0_u8, 1_u8, 2_u8])
        .expect("failed to write protobuf fixture");
    fs::write(scip_root.join("ignored.txt"), "x").expect("failed to write ignored fixture");

    let discovery = FriggMcpServer::collect_scip_artifact_digests(&workspace_root);
    assert_eq!(discovery.artifact_digests.len(), 2);
    assert_eq!(
        discovery
            .artifact_digests
            .iter()
            .map(|digest| digest.path.file_name().and_then(|name| name.to_str()))
            .collect::<Vec<_>>(),
        vec![Some("a.json"), Some("b.scip")]
    );
    assert_eq!(
        discovery
            .artifact_digests
            .iter()
            .map(|digest| digest.format.as_str())
            .collect::<Vec<_>>(),
        vec!["json", "protobuf"]
    );

    let _ = fs::remove_dir_all(workspace_root);
}

#[cfg(unix)]
#[test]
fn precise_artifact_discovery_rejects_symlink_escape() {
    let workspace_root = temp_workspace_root("scip-discovery-symlink-escape");
    let scip_root = workspace_root.join(".frigg/scip");
    fs::create_dir_all(&scip_root).expect("failed to create scip fixture directory");
    let outside_path = workspace_root.with_extension("outside.scip");
    fs::write(&outside_path, [0_u8, 1_u8, 2_u8]).expect("failed to write outside fixture");
    std::os::unix::fs::symlink(&outside_path, scip_root.join("leak.scip"))
        .expect("failed to create symlinked scip fixture");

    let discovery = FriggMcpServer::collect_scip_artifact_digests(&workspace_root);
    assert!(
        discovery.artifact_digests.is_empty(),
        "escaping symlinked SCIP artifacts must not be discovered for ingest"
    );

    let _ = fs::remove_dir_all(workspace_root);
    let _ = fs::remove_file(outside_path);
}

#[test]
fn symbol_corpus_files_have_a_language_with_symbols() {
    let digests = vec![
        FileMetadataDigest {
            path: PathBuf::from("src/lib.rs"),
            size_bytes: 10,
            mtime_ns: Some(1),
        },
        FileMetadataDigest {
            path: PathBuf::from("src/server.php"),
            size_bytes: 20,
            mtime_ns: Some(2),
        },
        FileMetadataDigest {
            path: PathBuf::from("src/app.ts"),
            size_bytes: 30,
            mtime_ns: Some(3),
        },
        FileMetadataDigest {
            path: PathBuf::from("README.md"),
            size_bytes: 40,
            mtime_ns: Some(4),
        },
        FileMetadataDigest {
            path: PathBuf::from("data.proto"),
            size_bytes: 50,
            mtime_ns: Some(5),
        },
    ];

    let (files, has_proto) = FriggMcpServer::symbol_corpus_files(&digests);

    assert!(has_proto);
    assert_eq!(files, [&digests[0], &digests[1], &digests[2]]);
}

#[test]
fn sync_precise_generation_total_failure_preserves_navigation_and_graph_caches() {
    let workspace_root = temp_workspace_root("sync-precise-cache-survive-total-failure");
    let bin_dir = temp_workspace_root("sync-precise-cache-survive-total-failure-bin");
    fs::create_dir_all(workspace_root.join("src")).expect("failed to create source fixture");
    fs::create_dir_all(&bin_dir).expect("failed to create fake bin dir");
    fs::write(
        workspace_root.join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n",
    )
    .expect("failed to write Cargo fixture");
    fs::write(workspace_root.join("src/lib.rs"), "pub fn alpha() {}\n")
        .expect("failed to write source fixture");
    write_scip_protobuf_fixture(&workspace_root, "fixture.scip");

    let _rust_analyzer = write_fake_precise_generator_script_with_body(
        &bin_dir,
        "rust-analyzer",
        r#"#!/bin/sh
if [ "${1:-}" = "--version" ] || [ "${1:-}" = "version" ]; then
  printf '%s\n' "rust-analyzer 1.85.0"
  exit 0
fi
printf '%s\n' "forced generation failure" >&2
exit 1
"#,
    );

    with_fake_precise_generator_path(&bin_dir, || {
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

        server.cache_heuristic_references(
            HeuristicReferenceCacheKey {
                repository_id: workspace.repository_id.clone(),
                symbol_id: "symbol-001".to_owned(),
                corpus_signature: "corpus-001".to_owned(),
                scip_signature: "scip-001".to_owned(),
            },
            Vec::new(),
            0,
            0,
            0,
            0,
        );
        server
            .prewarm_precise_graph_for_workspace(&workspace)
            .expect("precise graph prewarm should seed cache before sync generation");
        assert!(
            server
                .cached_precise_graph(&workspace.repository_id, &workspace.root)
                .is_some(),
            "precise graph cache should be seeded before sync generation"
        );
        let navigation_before = server
            .cache_state
            .heuristic_reference_cache
            .read()
            .expect("heuristic reference cache should not be poisoned")
            .keys()
            .filter(|key| key.repository_id == workspace.repository_id)
            .count();

        let run = generate_for_command_line(
            &server,
            &workspace.repository_id,
            &[String::from("Cargo.toml")],
        );
        assert!(matches!(
            run.action,
            crate::mcp::types::WorkspacePreciseGenerationAction::Triggered
        ));
        assert!(
            !run.generators.is_empty(),
            "sync precise generation should run at least one generator"
        );
        assert!(
            run.generators.iter().all(|item| {
                item.summary.status
                    != crate::mcp::types::WorkspacePreciseGenerationStatus::Succeeded
            }),
            "every selected generator should fail in this fixture"
        );

        assert!(
            server
                .cached_precise_graph(&workspace.repository_id, &workspace.root)
                .is_some(),
            "total generator failure must not evict the precise graph cache"
        );
        let navigation_after = server
            .cache_state
            .heuristic_reference_cache
            .read()
            .expect("heuristic reference cache should not be poisoned")
            .keys()
            .filter(|key| key.repository_id == workspace.repository_id)
            .count();
        assert_eq!(
            navigation_after, navigation_before,
            "total generator failure must not evict navigation helper caches"
        );
    });

    let _ = fs::remove_dir_all(workspace_root);
    let _ = fs::remove_dir_all(bin_dir);
}

#[test]
fn generated_scip_relations_reach_a_running_server_without_another_generation() {
    let workspace_root = temp_workspace_root("precise-relations-reach-server");
    let bin_dir = temp_workspace_root("precise-relations-reach-server-bin");
    fs::create_dir_all(workspace_root.join("src")).expect("failed to create source fixture");
    for (path, contents) in [
        (
            "Cargo.toml",
            "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n",
        ),
        ("src/lib.rs", "pub struct User;\n"),
        ("src/order.rs", "use crate::User;\n"),
    ] {
        fs::write(workspace_root.join(path), contents).expect("failed to write fixture");
    }

    let scip_fixture =
        fs::File::create(bin_dir.join("rust-analyzer.scip")).expect("scip fixture should open");
    let metadata = ScipMetadata {
        tool_name: "frigg-test",
        tool_version: "1.0.0",
        project_root: "file:///fixture",
    };
    let mut writer =
        ScipWriter::new(scip_fixture, &metadata).expect("scip metadata should persist");
    let user = "scip-rust pkg repo#User";
    writer
        .write_document(&ScipDocument {
            language: "rust",
            relative_path: "src/lib.rs",
            occurrences: &[ScipOccurrence {
                symbol: user,
                range: ScipRange::on_line(0, 11, 15),
                symbol_roles: 1,
            }],
            symbols: &[ScipSymbol {
                symbol: user,
                display_name: "User",
                kind: ScipSymbolKind::Class,
                relationships: &[],
            }],
        })
        .expect("definition should persist");
    writer
        .write_document(&ScipDocument {
            language: "rust",
            relative_path: "src/order.rs",
            occurrences: &[ScipOccurrence {
                symbol: user,
                range: ScipRange::on_line(0, 11, 15),
                symbol_roles: 8,
            }],
            symbols: &[],
        })
        .expect("reference should persist");
    writer.finish().expect("scip fixture should be complete");
    // Each run appends its number as an unknown field, so no two runs write the same bytes.
    let _rust_analyzer = write_fake_precise_generator_script_with_body(
        &bin_dir,
        "rust-analyzer",
        r#"#!/bin/sh
if [ "${1:-}" = "--version" ] || [ "${1:-}" = "version" ]; then
  printf '%s\n' "rust-analyzer 1.85.0"
  exit 0
fi
printf x >> "$0.runs"
cat "$0.scip"
printf '\172\002%02d' "$(($(wc -c < "$0.runs")))"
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
        fs::create_dir_all(workspace_root.join(".frigg")).expect("storage dir should be creatable");
        let snapshot_id = crate::indexer::index_repository(
            &workspace.runtime_repository_id,
            &workspace.root,
            &workspace.db_path,
            IndexMode::Full,
        )
        .expect("workspace should index")
        .snapshot_id;
        // Read through the running server's shared projection cache.
        let scip_relations = || {
            let (config, repository_ids) =
                server.scoped_search_config(std::slice::from_ref(&workspace));
            let repository = server
                .runtime_text_searcher_with_repository_ids(config, repository_ids)
                .first_repository_candidate_universe()
                .expect("expected manifest-backed repository");
            server
                .runtime_state
                .searcher_projection_store_service
                .load_read_only_path_relation_projections_for_repository(&repository, &snapshot_id)
                .expect("relations should load")
                .iter()
                .flat_map(|block| block.iter().map(move |relation| (block, relation)))
                .filter(|(block, relation)| block.name(relation.evidence_source) == "scip")
                .map(|(block, relation)| {
                    [relation.src, relation.dst].map(|path| block.path(path).to_owned())
                })
                .collect::<Vec<_>>()
        };
        assert!(scip_relations().is_empty());

        for run in 1..=2 {
            server.maybe_spawn_workspace_precise_generation(
                &workspace,
                &["Cargo.toml".to_owned()],
                &[],
            );
            for _ in 0..400 {
                let registry = server
                    .runtime_state
                    .runtime_task_registry
                    .read()
                    .expect("runtime task registry should not be poisoned");
                if !registry.has_active_task_for_repository(
                    RuntimeTaskKind::PreciseGenerate,
                    &workspace.repository_id,
                ) {
                    break;
                }
                drop(registry);
                std::thread::sleep(Duration::from_millis(25));
            }
            assert_eq!(scip_relations(), [["src/lib.rs", "src/order.rs"]]);
            let runs = fs::read(bin_dir.join("rust-analyzer.runs")).expect("generator should run");
            assert_eq!(
                runs.len(),
                run,
                "storing the rows must not start a generator"
            );
        }

        // Simulate an external rebuild with the same snapshot ID and no cache notification.
        fs::remove_file(workspace.root.join(".frigg/scip/rust.scip"))
            .expect("generated artifact should be removable");
        let rebuilt = crate::indexer::index_repository(
            &workspace.runtime_repository_id,
            &workspace.root,
            &workspace.db_path,
            IndexMode::ChangedOnly,
        )
        .expect("workspace should index again");
        assert_eq!(rebuilt.snapshot_id, snapshot_id);
        assert!(scip_relations().is_empty());
    });

    let _ = fs::remove_dir_all(workspace_root);
    let _ = fs::remove_dir_all(bin_dir);
}

#[cfg(unix)]
#[test]
fn precise_config_is_read_only_from_a_regular_file_of_limited_size() {
    let workspace_root = temp_workspace_root("precise-config-file");
    let config = workspace_root.join(".frigg/precise.json");
    let target = workspace_root.join("target.json");
    fs::create_dir_all(workspace_root.join(".frigg")).expect("failed to create state directory");
    std::os::unix::fs::symlink(&target, &config).expect("failed to link the config");
    let disables_rust = || {
        let (sender, receiver) = std::sync::mpsc::channel();
        let root = workspace_root.clone();
        std::thread::spawn(move || {
            let config = FriggMcpServer::load_workspace_precise_config(&root);
            sender.send(FriggMcpServer::workspace_precise_generator_disabled(
                &config, "rust",
            ))
        });
        receiver
            .recv_timeout(Duration::from_secs(20))
            .expect("reading the config should end")
    };

    let mut text = r#"{"precise": {"disabled_generators": ["rust"]}}"#.to_owned();
    fs::write(&target, &text).expect("failed to write config");
    assert!(disables_rust(), "a link to a config file is followed");

    text.push_str(&" ".repeat(1 << 20));
    fs::write(&target, &text).expect("failed to write config");
    assert!(!disables_rust(), "a file above the limit is not used");

    fs::remove_file(&target).expect("failed to remove config");
    let made = std::process::Command::new("mkfifo").arg(&target).status();
    assert!(made.is_ok_and(|status| status.success()));
    assert!(!disables_rust(), "a named pipe is not read");

    let _ = fs::remove_dir_all(workspace_root);
}

fn generate_for_command_line(
    server: &FriggMcpServer,
    repository_id: &str,
    changed_paths: &[String],
) -> crate::mcp::types::WorkspacePreciseGenerationRunSummary {
    let begun = server.begin_precise_generation(repository_id, changed_paths, &[], None, 2);
    server.finish_precise_generation(begun.expect("the generation should begin"))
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

/// Generation shares the index plan's snapshot, not a fresh file listing.
#[test]
fn edits_during_an_index_run_count_as_changed_in_the_next_one() {
    let workspace_root = temp_workspace_root("edits-during-index")
        .canonicalize()
        .expect("workspace root should canonicalize");
    let bin_dir = temp_workspace_root("edits-during-index-bin");
    fs::create_dir_all(workspace_root.join("src")).expect("failed to create source fixture");
    fs::create_dir_all(workspace_root.join(".frigg")).expect("failed to create a directory");
    let write = |path: &str, contents: &str| {
        fs::write(workspace_root.join(path), contents).expect("failed to write fixture");
    };
    write("Cargo.toml", "[package]\nname = \"demo\"\n");
    write("src/lib.rs", "pub mod gone;\npub fn run() {}\n");
    write("src/gone.rs", "pub fn gone() {}\n");

    with_fake_precise_generator_path(&bin_dir, || {
        let server = FriggMcpServer::new(
            FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
                .expect("workspace root must produce valid config"),
        );
        let workspace = server.known_workspaces().remove(0);
        let index = |mode: IndexMode, meanwhile: &dyn Fn()| {
            let mut begun = Err("there was no plan".to_owned());
            let summary = crate::indexer::index_repository_with_runtime_config_and_plan_callback(
                &workspace.runtime_repository_id,
                &workspace.root,
                &workspace.db_path,
                mode,
                &SemanticRuntimeConfig::default(),
                &SemanticRuntimeCredentials::default(),
                |plan| {
                    meanwhile();
                    begun = server.begin_precise_generation(
                        &workspace.repository_id,
                        &plan.changed_paths,
                        &plan.deleted_paths,
                        Some(plan),
                        2,
                    );
                    Ok(())
                },
            );
            let summary = summary.expect("the index should be written");
            let run = server.finish_precise_generation(begun.expect("the generation should begin"));
            let details = run.generators.into_iter().map(|item| item.summary.detail);
            let details = details.collect::<Option<Vec<_>>>().expect("details");
            (summary.changed_paths, summary.deleted_paths, details)
        };
        let precise_data = || {
            let id = &workspace.repository_id;
            server.take_cached_precise_graph(id);
            let budgets = server.find_references_resource_budgets();
            let data = server.precise_graph_for_repository_root(id, &workspace.root, budgets);
            let graph = data.expect("the index of Rust code should load").graph;
            let paths = ["src/lib.rs", "src/added.rs", "src/gone.rs"];
            let places = paths.map(|path| graph.precise_occurrences_for_file(id, path));
            assert!(!places[1].is_empty());
            format!("{:?} {places:?}", graph.precise_symbols_for_repository(id))
        };

        let (_, _, details) = index(IndexMode::Full, &|| {
            write(
                "src/lib.rs",
                "pub mod added;\npub fn run() { added::more() }\n",
            );
            write("src/added.rs", "pub fn more() {}\n");
            fs::remove_file(workspace_root.join("src/gone.rs")).expect("the file exists");
        });
        // The snapshot still lists the deleted `gone.rs` and omits the new `added.rs`.
        assert_eq!(details, ["files=2 read=2 resolved=2 unfinished=1"]);

        let (changed, deleted, details) = index(IndexMode::ChangedOnly, &|| ());
        assert_eq!(changed, ["src/added.rs", "src/lib.rs"]);
        assert_eq!(deleted, ["src/gone.rs"]);
        assert_eq!(details.len(), 1);
        let continued = precise_data();
        fs::remove_dir_all(workspace_root.join(".frigg/rust")).expect("there is an index");
        generate_for_command_line(&server, &workspace.repository_id, &[]);
        assert_eq!(continued, precise_data(), "it should be like a new index");

        let nothing = (Vec::new(), Vec::new(), Vec::new());
        assert_eq!(index(IndexMode::ChangedOnly, &|| ()), nothing);

        // Simulate interruption between the database update and the Rust index write.
        let names = ["index.scip", "index.state", "index.sources"];
        let own = names.map(|name| workspace_root.join(".frigg/rust").join(name));
        let outdated = own
            .each_ref()
            .map(|path| fs::read(path).expect("the file exists"));
        write("src/added.rs", "pub fn more() {}\npub fn most() {}\n");
        let edited = vec!["src/added.rs".to_owned()];
        let detail = vec!["files=2 read=1 resolved=1".to_owned()];
        let (changed, _, details) = index(IndexMode::ChangedOnly, &|| ());
        assert_eq!((changed, &details), (edited, &detail));
        for (path, bytes) in own.iter().zip(outdated) {
            fs::write(path, bytes).expect("the file is writable");
        }
        let only_precise = (Vec::new(), Vec::new(), detail);
        assert_eq!(index(IndexMode::ChangedOnly, &|| ()), only_precise);
        assert_eq!(index(IndexMode::ChangedOnly, &|| ()), nothing);
    });

    let _ = fs::remove_dir_all(workspace_root);
    let _ = fs::remove_dir_all(bin_dir);
}

#[test]
fn an_edit_loads_only_the_scip_data_that_it_makes_outdated() {
    let workspace_root = temp_workspace_root("scip-data-parts");
    let bin_dir = temp_workspace_root("scip-data-parts-bin");
    let write = |path: &str, contents: &str| {
        let path = workspace_root.join(path);
        fs::create_dir_all(path.parent().expect("the file has a parent"))
            .expect("failed to create fixture directory");
        fs::write(path, contents).expect("failed to write fixture");
    };
    let scip_file = |path: &str, line: usize| {
        let place = serde_json::json!({"symbol": "other . . . app/", "range": [line, 0, 3]});
        let document = serde_json::json!({"relative_path": path, "occurrences": [place]});
        serde_json::json!({ "documents": [document] }).to_string()
    };
    write("Cargo.toml", "[package]\nname = \"demo\"\n");
    write("src/lib.rs", "pub fn run() {}\n");
    write("app.ts", "export function app() {}\n");
    write(".frigg/scip/app.json", &scip_file("app.ts", 0));

    with_fake_precise_generator_path(&bin_dir, || {
        let server = FriggMcpServer::new(
            FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
                .expect("workspace root must produce valid config"),
        );
        let workspace = server.known_workspaces().remove(0);
        server
            .adopt_workspace(&workspace, true)
            .expect("server should adopt known workspace");
        let repository_id = &workspace.repository_id;
        let corpus = || {
            let corpora = server.collect_repository_symbol_corpora(Some(repository_id));
            corpora.expect("symbol corpus should build").remove(0)
        };
        let load = |corpus: &crate::mcp::server_state::RepositorySymbolCorpus| {
            server
                .precise_graph_for_corpus(corpus, server.find_references_resource_budgets())
                .expect("SCIP data should load")
        };
        let sources = workspace_root.join(".frigg/rust/index.sources");
        let made_from = || fs::read_to_string(&sources).unwrap_or_default();
        let wait_for_another = |old: &str| {
            for _ in 0..400 {
                if !made_from().is_empty() && made_from() != old {
                    return;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            panic!("the index should have been written");
        };
        generate_for_command_line(&server, repository_id, &[]);

        let last_corpus = corpus();
        let start = std::sync::Barrier::new(8);
        let all = std::thread::scope(|scope| {
            let requests = std::array::from_fn::<_, 8, _>(|_| {
                scope.spawn(|| {
                    start.wait();
                    load(&last_corpus)
                })
            });
            requests.map(|request| request.join().expect("a request should not panic"))
        });
        let [first, others @ ..] = all;
        let is_same = |other: &crate::mcp::server_state::CachedPreciseGraph| {
            Arc::ptr_eq(&other.graph, &first.graph)
        };
        assert!(others.iter().all(is_same), "requests should share one load");
        let [app, rust] = first.parts.as_slice() else {
            panic!("the index of Rust code should be a part of its own");
        };
        assert!(first.graph.precise_counts().occurrences > 1);
        let cache = server.cache_state.precise_graph_cache.read();
        let cached_bytes = cache.expect("the cache should work").total_bytes();
        assert_eq!(cached_bytes, first.graph.estimated_heap_bytes());
        assert!(cached_bytes > app.graph.estimated_heap_bytes());

        // A TypeScript edit leaves the built-in Rust index current.
        write("app.ts", "\nexport function app() {}\n");
        let last_corpus = corpus();
        assert!(is_same(&load(&last_corpus)));

        // The old corpus signature reuses the previous freshness check.
        let before = made_from();
        write("src/lib.rs", "\npub fn run() {}\n");
        assert!(is_same(&load(&last_corpus)));
        assert_eq!(made_from(), before);
        let edited = load(&corpus());
        assert_eq!(edited.parts.len(), 1, "an outdated index is not used");
        assert!(Arc::ptr_eq(&edited.parts[0], app));
        wait_for_another(&before);
        let renewed = load(&corpus());
        assert!(Arc::ptr_eq(&renewed.parts[0], app));
        assert!(!Arc::ptr_eq(&renewed.parts[1], rust));

        // Retry only the failed file set after an edit.
        let rust = &renewed.parts[1];
        write(".frigg/scip/app.json", "broken");
        let broken = load(&corpus());
        assert_eq!(broken.ingest_stats.artifacts_failed, 1);
        assert_eq!(broken.ingest_stats.artifacts_ingested, 1);
        write("app.ts", "export function app() {}\n");
        let retried = load(&corpus());
        assert!(!Arc::ptr_eq(&retried.parts[0], &broken.parts[0]));
        for later in [&broken, &retried] {
            assert!(Arc::ptr_eq(&later.parts[1], rust));
        }

        // External Rust coverage immediately supersedes the built-in index.
        write(".frigg/scip/app.json", &scip_file("src/lib.rs", 1));
        let other = load(&corpus());
        assert_eq!(other.parts.len(), 1);
        assert_eq!(other.graph.precise_counts().occurrences, 1);
    });

    let _ = fs::remove_dir_all(workspace_root);
    let _ = fs::remove_dir_all(bin_dir);
}

/// Without a watcher, a request can trigger a refresh without naming the added file.
#[test]
fn a_file_that_is_added_during_a_run_is_in_the_next_one() {
    let workspace_root = temp_workspace_root("added-during-a-run");
    let bin_dir = temp_workspace_root("added-during-a-run-bin");
    let write = |path: &str, contents: &str| {
        fs::write(workspace_root.join(path), contents).expect("failed to write fixture");
    };
    write("one.toy", "type One\n  two : One\n");
    let sources = || {
        let path = workspace_root.join(".frigg/toy/index.sources");
        fs::read_to_string(path).unwrap_or_default()
    };
    let wait_until = |is_done: &dyn Fn() -> bool| {
        for _ in 0..400 {
            if is_done() {
                return;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        panic!("it should end: {}", sources());
    };

    with_fake_precise_generator_path(&bin_dir, || {
        let server = FriggMcpServer::new(
            FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
                .expect("workspace root must produce valid config"),
        );
        let workspace = server.known_workspaces().remove(0);
        server
            .adopt_workspace(&workspace, true)
            .expect("server should adopt known workspace");
        let repository_id = &workspace.repository_id;
        generate_for_command_line(&server, repository_id, &[]);
        let first = sources();
        assert!(first.contains("one.toy"), "{first}");

        // The writer lock gates the source scan. The pending-path lock gates task completion.
        let lock = fs::File::options()
            .write(true)
            .open(workspace_root.join(".frigg/toy-lock.unfinished"))
            .expect("there should be a lock");
        lock.lock().expect("nobody else has the lock");
        write("one.toy", "type One\n  three : One\n");
        let edited = [String::from("one.toy")];
        let action = server.maybe_spawn_workspace_precise_generation(&workspace, &edited, &[]);
        assert_eq!(
            action,
            crate::mcp::types::WorkspacePreciseGenerationAction::Triggered
        );
        let mut pending = server
            .runtime_state
            .precise_generation_pending_dirty_paths
            .write()
            .expect("precise generation pending dirty paths should not be poisoned");
        drop(lock);
        wait_until(&|| sources() != first);
        write("added.toy", "type Added\n");
        write("new.ts", "export const n = 1;\n");
        FriggMcpServer::record_pending_precise_dirty_paths_locked(
            &mut pending,
            repository_id,
            &[],
            &[],
            &["toy"],
        );
        drop(pending);
        wait_until(&|| sources().contains("added.toy"));
        assert!(!workspace_root.join(".frigg/typescript").exists());
    });

    let _ = fs::remove_dir_all(workspace_root);
    let _ = fs::remove_dir_all(bin_dir);
}

/// Prewarming must not start a rebuild loop when sources keep changing.
#[test]
fn what_a_run_wrote_is_loaded_without_starting_another_run() {
    let workspace_root = temp_workspace_root("load-after-a-run");
    let bin_dir = temp_workspace_root("load-after-a-run-bin");
    let write = |path: &str, contents: &str| {
        let path = workspace_root.join(path);
        fs::create_dir_all(path.parent().expect("the file has a parent"))
            .expect("failed to create fixture directory");
        fs::write(path, contents).expect("failed to write fixture");
    };
    write("Cargo.toml", "[package]\nname = \"demo\"\n");
    write("src/lib.rs", "pub fn run() {}\n");
    write("one.toy", "type One\n  two : One\n");

    with_fake_precise_generator_path(&bin_dir, || {
        let server = FriggMcpServer::new(
            FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
                .expect("workspace root must produce valid config"),
        );
        let workspace = server.known_workspaces().remove(0);
        server
            .adopt_workspace(&workspace, true)
            .expect("server should adopt known workspace");
        let repository_id = &workspace.repository_id;
        let ask = || {
            let corpora = server.collect_repository_symbol_corpora(Some(repository_id));
            let corpus = corpora.expect("symbol corpus should build").remove(0);
            server
                .precise_graph_for_corpus(&corpus, server.find_references_resource_budgets())
                .expect("SCIP data should load")
        };
        let wait_until = |is_done: &dyn Fn() -> bool| {
            for _ in 0..400 {
                if is_done() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            panic!("it should end");
        };
        let is_running = || {
            let registry = server.runtime_state.runtime_task_registry.read();
            let registry = registry.expect("runtime task registry should not be poisoned");
            registry.has_active_task_for_repository(RuntimeTaskKind::PreciseGenerate, repository_id)
        };
        let rust_sources = || {
            fs::read_to_string(workspace_root.join(".frigg/rust/index.sources"))
                .expect("there should be an index of Rust code")
        };
        generate_for_command_line(&server, repository_id, &[]);
        let first = ask();
        assert_eq!(first.parts.len(), 3);
        let before = rust_sources();

        // Hold the toy writer while Rust changes without a watcher notification.
        let lock = fs::File::options()
            .write(true)
            .open(workspace_root.join(".frigg/toy-lock.unfinished"))
            .expect("there should be a lock");
        lock.lock().expect("nobody else has the lock");
        write("one.toy", "type One\n  three : One\n");
        let edited = [String::from("one.toy")];
        let action = server.maybe_spawn_workspace_precise_generation(&workspace, &edited, &[]);
        assert_eq!(
            action,
            crate::mcp::types::WorkspacePreciseGenerationAction::Triggered
        );
        write("src/lib.rs", "\npub fn run() {}\n");
        drop(lock);

        let loaded = || server.cached_precise_graph(repository_id, &workspace.root);
        wait_until(&|| loaded().is_some());
        wait_until(&|| !is_running());
        assert_eq!(rust_sources(), before);
        let loaded = loaded().expect("nothing should have changed");
        assert_eq!(loaded.parts.len(), 2);
        // Retain the stale Rust graph for incremental loading, not for queries.
        assert!(Arc::ptr_eq(&loaded.outdated[0], &first.parts[1]));

        // Only a foreground request should trigger the Rust rebuild.
        wait_until(&|| ask().parts.len() == 3);
        assert_ne!(rust_sources(), before);
    });

    let _ = fs::remove_dir_all(workspace_root);
    let _ = fs::remove_dir_all(bin_dir);
}

/// The toy language has no external tool, root manifest, or corpus symbols.
#[test]
fn every_language_that_frigg_resolves_has_an_index_of_its_own() {
    // Match the plan's canonical path even when the macOS temp directory is a symlink.
    let workspace_root = temp_workspace_root("own-indexes")
        .canonicalize()
        .expect("workspace root should canonicalize");
    let bin_dir = temp_workspace_root("own-indexes-bin");
    let write = |path: &str, contents: &str| {
        let path = workspace_root.join(path);
        fs::create_dir_all(path.parent().expect("the file has a parent"))
            .expect("failed to create fixture directory");
        fs::write(path, contents).expect("failed to write fixture");
    };
    write("Cargo.toml", "[package]\nname = \"demo\"\n");
    write("src/lib.rs", "pub fn run() {}\n");
    write("toys/one.toy", "type One\n  two : One\n");
    let app = "use one\nstart() : One\n  do start().two\n  do missing.two\n";
    write("toys/app.toy", app);

    with_fake_precise_generator_path(&bin_dir, || {
        let server = FriggMcpServer::new(
            FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
                .expect("workspace root must produce valid config"),
        );
        let workspace = server.known_workspaces().remove(0);
        server
            .adopt_workspace(&workspace, true)
            .expect("server should adopt known workspace");
        let repository_id = &workspace.repository_id;
        let generate = |changed: &[&str]| {
            let changed = changed.iter().map(|path| (*path).to_owned());
            let changed = changed.collect::<Vec<_>>();
            let run = generate_for_command_line(&server, repository_id, &changed).generators;
            let results = run.into_iter().map(|item| {
                assert_eq!(
                    item.summary.artifact_path.as_ref(),
                    Some(&item.expected_output_path)
                );
                let detail = item.summary.detail.unwrap_or_default();
                format!("{} {detail}", item.generator_id)
            });
            results.collect::<Vec<_>>()
        };
        let load = || {
            let corpora = server.collect_repository_symbol_corpora(Some(repository_id));
            let corpus = corpora.expect("symbol corpus should build").remove(0);
            server
                .precise_graph_for_corpus(&corpus, server.find_references_resource_budgets())
                .expect("SCIP data should load")
        };
        let states = || {
            ["rust", "toy"].map(|language| {
                let sources = workspace_root.join(".frigg").join(language);
                fs::read_to_string(sources.join("index.sources")).unwrap_or_default()
            })
        };

        let toy_index = workspace_root.join(".frigg/toy/index.scip");
        let begun = server.begin_precise_generation(repository_id, &[], &[], None, 1);
        let plan = begun.expect("there should be a plan").plan();
        let mut planned = plan.generators.into_iter();
        let planned = planned.find(|item| item.generator_id == "toy");
        assert_eq!(
            planned.map(|item| item.expected_output_path),
            Some(toy_index.display().to_string())
        );
        let all = [
            "rust files=1 read=2 resolved=1",
            "toy files=2 read=2 resolved=2",
        ];
        assert_eq!(generate(&[]), all);
        assert!(generate(&[]).is_empty());
        assert!(generate(&["toys/one.toy", "src/lib.rs"]).is_empty());
        let first = load();
        let [_, rust, toy] = first.parts.as_slice() else {
            panic!("each index should be a part of its own");
        };
        let two = |graph: &crate::graph::SymbolGraph, line: usize| {
            let path = "toys/app.toy";
            let mut target = graph.precise_symbols_at_location(repository_id, path, line, Some(14));
            let target = target.pop().expect("the name should be linked");
            let definitions = graph.precise_definitions_for_symbol(repository_id, &target.symbol);
            let places = definitions.into_iter().map(|place| place.path);
            let open = graph.open_places_with_name_of(repository_id, &target);
            (places.collect::<Vec<_>>(), open)
        };
        // The unknown receiver in `missing.two` leaves one possible use unresolved.
        let answer = (vec!["toys/one.toy".to_owned()], Some(1));
        assert_eq!(two(&first.graph, 3), answer);

        // The watcher should rebuild only the edited language without waiting for a request.
        let before = states();
        let report = server.repository_cache_invalidation_callback();
        write("toys/app.toy", &format!("\n{app}"));
        // Duplicate notifications can arrive mid-run.
        for paths in [["src/lib.rs"], ["toys/app.toy"], ["toys/app.toy"]] {
            let paths = paths.map(str::to_owned);
            report(
                repository_id,
                RepositoryCacheInvalidation::FilesChanged(&paths),
            );
        }
        for _ in 0..400 {
            let [_, toy] = states();
            if !toy.is_empty() && toy != before[1] {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        assert_eq!(states()[0], before[0]);
        // A cached repository should prewarm the replacement graph.
        let is_loaded = || {
            let loaded = server.cached_precise_graph(repository_id, &workspace_root);
            loaded.is_some()
        };
        for _ in 0..400 {
            if is_loaded() {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        assert!(is_loaded());
        let second = load();
        assert!(Arc::ptr_eq(&second.parts[1], rust));
        assert!(!Arc::ptr_eq(&second.parts[2], toy));
        assert_eq!(two(&second.graph, 4), answer);

        let runs = || {
            for _ in 0..400 {
                let registry = server.runtime_state.runtime_task_registry.read();
                let registry = registry.expect("runtime task registry should not be poisoned");
                let kind = RuntimeTaskKind::PreciseGenerate;
                if !registry.has_active_task_for_repository(kind, repository_id) {
                    let mut tasks = registry.recent_tasks();
                    tasks.retain(|task| task.kind == kind);
                    let tasks = tasks.into_iter().map(|task| (task.task_id, task.status));
                    return tasks.collect::<Vec<_>>();
                }
                drop(registry);
                std::thread::sleep(Duration::from_millis(25));
            }
            panic!("the run should have ended");
        };

        // A watcher edit must not repopulate a released cache.
        server.take_cached_precise_graph(repository_id);
        let before = states();
        write("toys/app.toy", &format!("\n\n{app}"));
        let paths = ["toys/app.toy".to_owned()];
        report(
            repository_id,
            RepositoryCacheInvalidation::FilesChanged(&paths),
        );
        for _ in 0..400 {
            if states()[1] != before[1] {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        runs();
        std::thread::sleep(Duration::from_millis(200));
        assert!(!is_loaded());

        // User-provided SCIP takes precedence even without a configured external generator.
        let place = serde_json::json!({"symbol": "other . . . app/", "range": [0, 0, 3]});
        let document = serde_json::json!({"relative_path": "toys/app.toy", "occurrences": [place]});
        let other = serde_json::json!({ "documents": [document] }).to_string();
        write(".frigg/scip/other.json", &other);
        write("toys/app.toy", app);
        write("src/lib.rs", "\npub fn run() {}\n");
        assert_eq!(load().parts.len(), 1);
        for _ in 0..400 {
            if load().parts.len() == 2 {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        // Wait for any queued recheck before testing CLI generation.
        runs();
        assert!(generate(&[]).is_empty());
        fs::remove_file(workspace_root.join(".frigg/scip/other.json"))
            .expect("failed to remove an index");
        // Removing the external artifact exposes the stale toy index even on a Rust-only delta.
        let renewed = ["toy files=2 read=1 resolved=1"];
        assert_eq!(generate(&["src/lib.rs"]), renewed);
        assert!(generate(&["toys/app.toy"]).is_empty());
        assert_eq!(load().parts.len(), 3);

        // A failed integrity check should trigger a rebuild on the next request.
        let mut damaged = fs::read(&toy_index).expect("there should be an index");
        let end = damaged.len();
        damaged[end - 20] ^= 1;
        fs::write(&toy_index, damaged).expect("failed to damage the index");
        // Disk corruption does not affect documents already loaded into memory.
        assert_eq!(load().ingest_stats.artifacts_failed, 0);
        server.take_cached_precise_graph(repository_id);
        assert_eq!(load().ingest_stats.artifacts_failed, 1);
        for _ in 0..400 {
            if load().parts.len() == 3 {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        assert_eq!(load().ingest_stats.artifacts_ingested, 2);
        assert_eq!(two(&load().graph, 3), answer);

        // Retry a failed write after an edit, not on every request.
        let in_the_way = workspace_root.join(".frigg/toy-index.state.unfinished");
        let report_edit = || {
            let paths = ["toys/app.toy".to_owned()];
            report(
                repository_id,
                RepositoryCacheInvalidation::FilesChanged(&paths),
            );
        };
        // Bounded task history can evict earlier runs.
        let last_run = || runs().into_iter().next();
        let mut failures = BTreeSet::new();
        let mut expect_one_failure = || {
            assert_eq!(load().parts.len(), 2);
            let last = last_run();
            let earlier = failures.len();
            let failed = runs()
                .into_iter()
                .filter(|run| run.1 == RuntimeTaskStatus::Failed);
            failures.extend(failed.map(|run| run.0));
            assert_eq!(failures.len(), earlier + 1);
            assert_eq!(load().parts.len(), 2);
            assert!(load().ingest_stats.being_written.is_empty());
            assert_eq!(last_run(), last);
        };
        let expect_success = || {
            let before = last_run();
            report_edit();
            assert_ne!(last_run(), before);
            assert_eq!(load().parts.len(), 3);
        };
        let expect_success_without_a_watcher = || {
            assert_eq!(load().parts.len(), 2);
            runs();
            assert_eq!(load().parts.len(), 3);
        };
        fs::create_dir(&in_the_way).expect("failed to create a directory");
        write("toys/app.toy", &format!("\n{app}"));
        expect_one_failure();
        fs::remove_dir(&in_the_way).expect("failed to remove a directory");
        expect_success();

        // Isolate resolver panics for request, watcher, and CLI generation paths.
        let broken = |line: &str| write("toys/app.toy", &format!("{app}{line}\npanic\n"));
        broken("");
        expect_one_failure();
        write("toys/app.toy", &format!("{app}more()\n"));
        expect_success_without_a_watcher();
        // A request can race with the watcher or arrive after the failure.
        for (line, is_over) in [("more()", false), ("again()", true)] {
            broken(line);
            report_edit();
            if is_over {
                runs();
            }
            expect_one_failure();
        }
        for threads in [1, 2] {
            broken(&format!("more{threads}()"));
            let changed = ["toys/app.toy".to_owned()];
            let begun =
                server.begin_precise_generation(repository_id, &changed, &[], None, threads);
            let begun = begun.expect("the generation should begin");
            let run = server.finish_precise_generation(begun).generators;
            let [toy] = run.as_slice() else {
                panic!("only one language should have work");
            };
            let class = crate::mcp::types::WorkspacePreciseFailureClass::ToolPanic;
            assert_eq!(toy.summary.failure_class, Some(class));
        }
        write("toys/app.toy", app);
        expect_success();

        // Disabling a generator also hides its existing index.
        write(
            ".frigg/precise.json",
            r#"{"precise": {"disabled_generators": ["toy"]}}"#,
        );
        assert_eq!(load().parts.len(), 2);
    });

    let _ = fs::remove_dir_all(workspace_root);
    let _ = fs::remove_dir_all(bin_dir);
}

/// The listing stays unchanged with a targeted watcher report, a full report, or no report.
#[test]
fn an_own_index_is_outdated_after_an_edit_that_keeps_size_and_date() {
    let workspace_root = temp_workspace_root("own-index-same-date");
    let bin_dir = temp_workspace_root("own-index-same-date-bin");
    let app = workspace_root.join("app.toy");
    let lines = ["  do start().two\n", "  do missing.two\n"];
    let known_first = format!("use one\nstart() : One\n{}{}", lines[0], lines[1]);
    let known_last = format!("use one\nstart() : One\n{}{}", lines[1], lines[0]);
    fs::create_dir_all(&workspace_root).expect("failed to create the workspace");
    fs::write(workspace_root.join("one.toy"), "type One\n  two : One\n")
        .expect("failed to write fixture");

    let runtime = tokio::runtime::Runtime::new().expect("a runtime should start");
    let _runtime = runtime.enter();
    let edited = ["app.toy".to_owned()];
    let named = RepositoryCacheInvalidation::FilesChanged(&edited);
    let unknown = RepositoryCacheInvalidation::Unknown;
    with_fake_precise_generator_path(&bin_dir, || {
        for change in [Some(named), Some(unknown), None] {
            fs::write(&app, &known_first).expect("failed to write fixture");
            let written = fs::metadata(&app).and_then(|found| found.modified());
            let written = written.expect("the file has a date");
            let mut config = FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
                .expect("workspace root must produce valid config");
            config.watch.mode = WatchMode::On;
            let server = FriggMcpServer::new(config.clone());
            if change.is_some() {
                // Suppress automatic notifications so only the simulated report reaches the server.
                let watcher = maybe_start_watch_runtime(
                    &config,
                    RuntimeTransportKind::Stdio,
                    Arc::new(RwLock::new(RuntimeTaskRegistry::new())),
                    Arc::new(RwLock::new(ValidatedManifestCandidateCache::default())),
                    None,
                );
                let watcher = watcher.expect("the watcher should start");
                server.set_watch_runtime(watcher.map(Arc::new));
            }
            let workspace = server.known_workspaces().remove(0);
            server
                .adopt_workspace(&workspace, true)
                .expect("server should adopt known workspace");
            let repository_id = &workspace.repository_id;
            if change.is_none() {
                let database = crate::storage::ensure_provenance_db_parent_dir(&workspace_root)
                    .expect("storage path should resolve");
                Storage::new(&database)
                    .initialize()
                    .expect("storage should initialize");
                crate::indexer::index_repository_with_runtime_config(
                    &workspace.runtime_repository_id,
                    &workspace.root,
                    &database,
                    IndexMode::Full,
                    &SemanticRuntimeConfig::default(),
                    &SemanticRuntimeCredentials::default(),
                )
                .expect("index should succeed");
            }
            generate_for_command_line(&server, repository_id, &[]);
            let known = || {
                let corpora = server.collect_repository_symbol_corpora(Some(repository_id));
                let corpus = corpora.expect("symbol corpus should build").remove(0);
                let graph = server
                    .precise_graph_for_corpus(&corpus, server.find_references_resource_budgets())
                    .expect("SCIP data should load");
                let symbol = |line| {
                    let graph = &graph.graph;
                    graph.precise_symbols_at_location(repository_id, "app.toy", line, Some(14))
                };
                let mut lines = vec![3, 4];
                lines.retain(|line| !symbol(*line).is_empty());
                lines
            };
            assert_eq!(known(), [3]);

            fs::write(&app, &known_last).expect("failed to edit fixture");
            let file = fs::File::options().write(true).open(&app);
            file.and_then(|file| file.set_modified(written))
                .expect("the date should be restorable");
            if let Some(change) = change {
                server.repository_cache_invalidation_callback()(repository_id, change);
            }
            let mut answer = known();
            for _ in 0..400 {
                if !answer.is_empty() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(25));
                answer = known();
            }
            assert_eq!(answer, [4], "{change:?}");
            server.set_watch_runtime(None);
        }
    });

    let _ = fs::remove_dir_all(workspace_root);
    let _ = fs::remove_dir_all(bin_dir);
}

#[test]
fn navigation_is_precise_without_a_tool() {
    let workspace_root = temp_workspace_root("own-lua-goose-index");
    let search_path = |directory: &str| format!("{{\"runtime.path\": [\"{directory}/?.lua\"]}}");
    let settings = workspace_root.join(".luarc.json");
    fs::write(&settings, search_path("one")).expect("failed to write fixture");
    for directory in ["one", "two"] {
        fs::create_dir(workspace_root.join(directory)).expect("failed to create a directory");
        let path = workspace_root.join(directory).join("part.lua");
        fs::write(path, "return { size = 1 }\n").expect("failed to write fixture");
    }
    for directory in ["store", "web"] {
        fs::create_dir(workspace_root.join(directory)).expect("failed to create a directory");
    }
    for (path, contents) in [
        ("part_size.lua", "return require(\"part\").size\n"),
        (
            "util.lua",
            "local M = {}\nfunction M.load(name)\nreturn name\nend\nreturn M\n",
        ),
        (
            "app.lua",
            "local util = require \"util\"\nlocal other = {}\nfunction other.load() end\n\
             local function run()\nutil.load \"a\"\nutil.load { 1 }\nother.load()\n\
             local late = require \"util\"\nreturn util.load, late\nend\nreturn run\n",
        ),
        (
            "main.goose",
            "struct Cat { age: i64 }\nstruct Dog { age: i64 }\nfn feed(c: Cat) {}\n\
             fn feed(d: Dog) {}\nfn main() {\nlet dog = Dog { age: 1 };\nfeed(dog);\n}\n",
        ),
        (
            "tsconfig.json",
            "{ \"compilerOptions\": { \"paths\": { \"@/*\": [\"./web/*\"] } } }\n",
        ),
        (
            "web/cart.ts",
            "export class Cart {\nclear() {}\n}\nexport class Shop {\nclear() {}\n\
             cart = new Cart();\n}\n",
        ),
        (
            "web/page.tsx",
            "import { Shop } from '@/cart';\nexport const Page = (props: { shop: Shop }) =>\n\
             <a onClick={() => props.shop.cart.clear()} />;\n",
        ),
        ("go.mod", "module example.com/app\n"),
        (
            "store/store.go",
            "package store\n\ntype Store struct{}\n\nfunc (Store) Load() {}\n",
        ),
        (
            "main.go",
            "package main\n\nimport \"example.com/app/store\"\n\ntype disk struct{}\n\n\
             func (disk) Load() {}\n\nfunc main() {\nvar s store.Store\ns.Load()\n\
             disk{}.Load()\n}\n",
        ),
        (
            "Shape.java",
            "package shapes;\n\npublic interface Shape {\n    int area();\n}\n",
        ),
        (
            "Square.kt",
            "package shapes\n\nclass Square(val side: Int) : Shape {\n\
             override fun area() = side * side\n}\n\nfun area(shape: Shape) = shape.area()\n",
        ),
        (
            "Main.java",
            "package shapes;\n\nclass Main {\n    int area(Square square) {\n\
             return square.area() + square.getSide() + SquareKt.area(square);\n}\n}\n",
        ),
    ] {
        fs::write(workspace_root.join(path), contents).expect("failed to write fixture");
    }
    // A Latin-1 `é` exercises invalid UTF-8 before a call on the same line.
    let old = b"-- caf\xe9\nlocal M = {}\nfunction M.play() end\n\
                local s = \"\xe9\" require(\"util\").load \"a\"\nreturn M\n";
    fs::write(workspace_root.join("old.lua"), old).expect("failed to write fixture");
    let play = "require(\"old\").play()\nrequire(\"util\").load \"a\"\n";
    fs::write(workspace_root.join("play.lua"), play).expect("failed to write fixture");
    let server = FriggMcpServer::new(
        FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
            .expect("workspace root must produce valid config"),
    );
    let workspace = server.known_workspaces().remove(0);
    server
        .adopt_workspace(&workspace, true)
        .expect("server should adopt known workspace");
    // Isolate built-in resolution from locally installed generators.
    let run = with_fake_precise_generator_path(&workspace_root, || {
        generate_for_command_line(&server, &workspace.repository_id, &[])
    });
    let details = run.generators.into_iter();
    let details = details.map(|item| (item.generator_id, item.summary.detail.unwrap_or_default()));
    assert_eq!(
        details.collect::<Vec<_>>(),
        [
            ("go".to_owned(), "files=2 read=3 resolved=2".to_owned()),
            (
                "typescript".to_owned(),
                "files=2 read=3 resolved=2".to_owned()
            ),
            ("kotlin".to_owned(), "files=3 read=3 resolved=3".to_owned()),
            ("lua".to_owned(), "files=7 read=8 resolved=7".to_owned()),
            ("goose".to_owned(), "files=1 read=1 resolved=1".to_owned()),
        ]
    );

    let runtime = tokio::runtime::Runtime::new().expect("runtime should start");
    macro_rules! ask {
        ($tool:ident, $params:ident, $path:expr, $line:expr, $column:expr) => {{
            let params = $params {
                path: Some($path.to_owned()),
                line: Some($line),
                column: Some($column),
                ..Default::default()
            };
            let response = runtime.block_on(server.$tool(Parameters(params)));
            response.expect("there should be an answer").0
        }};
    }
    let definition = |path: &str, line: usize, column: usize| {
        let response = ask!(go_to_definition, GoToDefinitionParams, path, line, column);
        let precise = response.matches.into_iter();
        let precise = precise.filter(|found| found.precision.as_deref() == Some("precise"));
        let places = precise.map(|found| format!("{}:{}", found.path, found.line));
        places.collect::<Vec<_>>()
    };
    // Lua and Goose each define two functions with the same name.
    assert_eq!(definition("app.lua", 5, 7), ["util.lua:2"]);
    assert_eq!(definition("app.lua", 7, 8), ["app.lua:3"]);
    assert_eq!(definition("main.goose", 7, 2), ["main.goose:4"]);
    assert_eq!(definition("main.goose", 6, 17), ["main.goose:2"]);
    assert_eq!(definition("play.lua", 1, 16), ["old.lua:3"]);
    assert_eq!(definition("main.go", 11, 3), ["store/store.go:5"]);
    assert_eq!(definition("main.go", 12, 8), ["main.go:7"]);
    assert_eq!(definition("web/page.tsx", 3, 36), ["web/cart.ts:2"]);
    assert_eq!(definition("Main.java", 5, 15), ["Square.kt:4"]);
    assert_eq!(definition("Main.java", 5, 31), ["Square.kt:3"]);
    assert_eq!(definition("Main.java", 5, 52), ["Square.kt:7"]);
    assert_eq!(definition("Square.kt", 7, 34), ["Shape.java:4"]);

    // Lua allows calls without parentheses, but `"util"` in `require "util"` is an argument.
    let calls = ask!(outgoing_calls, OutgoingCallsParams, "app.lua", 4, 17).matches;
    let calls = calls.into_iter().map(|call| (call.path, call.call_line));
    assert_eq!(
        calls.collect::<Vec<_>>(),
        [("app.lua", 7), ("util.lua", 5), ("util.lua", 6)]
            .map(|(path, line)| (path.to_owned(), Some(line)))
    );
    let callers = ask!(incoming_calls, IncomingCallsParams, "util.lua", 2, 12).matches;
    let callers = callers.into_iter();
    let callers = callers.map(|call| (call.source_symbol, call.call_line, call.relation));
    assert_eq!(
        callers.collect::<Vec<_>>(),
        [
            ("run", 5, "calls"),
            ("run", 6, "calls"),
            // Returning util.load on line 9 is not a call.
            // Top-level calls belong to the file.
            ("old.lua", 4, "calls"),
            ("play.lua", 2, "calls")
        ]
        .map(|(caller, line, relation)| (
            caller.to_owned(),
            Some(line),
            relation.to_owned()
        ))
    );
    let _ = fs::remove_dir_all(workspace_root);
}

/// Unresolved names with plausible namesakes or enclosing definitions.
const FILES_WITH_OPEN_NAMES: [(&str, &str); 9] = [
    ("Cargo.toml", "[package]\nname = \"demo\"\n"),
    (
        "src/lib.rs",
        "pub struct Reel { pub size: u8 }\npub fn run() { // try empty()\nlet _ = missing().size;\n}\n\
         impl Reel {\npub fn empty() -> Self { missing() }\n}\n\
         impl Small for (Reel, u8) {\nfn small() -> Self { missing() }\n}\n\
         pub trait Small {\nfn small() -> Self;\n}\n\
         macro_rules! keep { ($($item:item)*) => { $($item)* } }\n\
         keep! { impl Reel {\npub fn kept() -> Self { missing() }\n} }\n\
         pub struct Case<T>(T);\n\
         macro_rules! wrap { (impl $t:ident $body:tt) => { impl Case<$t> $body } }\n\
         wrap! { impl Reel {\npub fn wrapped() -> Self { missing() }\n} }\n",
    ),
    (
        "main.goose",
        "import image;\nfn main() {}\nfn unused<T>(p: Pixel&, t: T) {}\n",
    ),
    ("image.goose", "namespace image;\nstruct Pixel { x: i64 }\n"),
    (
        "part.lua",
        "local part = {}\nfunction part:display() end\nreturn part\n",
    ),
    (
        "run.lua",
        "local function draw(widget)\n    widget:display()\nend\nreturn draw\n",
    ),
    (
        "ui.nim",
        "proc refresh() = discard\nproc script(): string =\n  \"\"\"refresh();\"\"\"\n",
    ),
    (
        "app/Cart.php",
        "<?php\nclass Cart { function price() {} }\n",
    ),
    (
        "resources/views/cart.blade.php",
        "<x-price.missing />\n<script>refresh();</script>\n<x-input :attributes=\"['x-on:change' => 'refresh()']\"\n    maxWidth=\"300\" />\n",
    ),
];

type QuestionBesideOpenNames = (&'static str, usize, Option<&'static str>);

fn ask_beside_open_names(
    questions: &[QuestionBesideOpenNames],
    mut check: impl FnMut(QuestionBesideOpenNames, &'static str, Value),
) {
    let files = BTreeMap::from(FILES_WITH_OPEN_NAMES);
    with_indexed_files(&FILES_WITH_OPEN_NAMES, |server| {
        for (path, line, text) in questions {
            let mut question = json!({"path": path, "line": line});
            if let Some(text) = text {
                question["column"] = json!(column_of(files[path], *line, text));
            }
            for (tool, answer) in navigation_answers(server, &question) {
                check((*path, *line, *text), tool, answer);
            }
        }
    });
}

/// Index the fixtures with built-in resolvers only, regardless of installed tools.
fn with_indexed_files(files: &[(&str, &str)], test: impl FnOnce(&FriggMcpServer)) {
    let bin_dir = temp_workspace_root("no-generators");
    with_fake_precise_generator_path(&bin_dir, || {
        let workspace_root = temp_workspace_root("navigation-indexed-files");
        for (path, contents) in files {
            let path = workspace_root.join(path);
            fs::create_dir_all(path.parent().expect("a file is in a directory"))
                .expect("failed to create a directory");
            fs::write(path, contents).expect("failed to write fixture");
        }
        let server = FriggMcpServer::new(
            FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
                .expect("workspace root must produce valid config"),
        );
        let workspace = server.known_workspaces().remove(0);
        fs::create_dir_all(workspace_root.join(".frigg")).expect("failed to create a directory");
        crate::indexer::index_repository(
            &workspace.runtime_repository_id,
            &workspace.root,
            &workspace.db_path,
            IndexMode::Full,
        )
        .expect("the repository should be indexed");
        server
            .adopt_workspace(&workspace, true)
            .expect("server should adopt known workspace");
        generate_for_command_line(&server, &workspace.repository_id, &[]);
        test(&server);
        let _ = fs::remove_dir_all(&workspace_root);
    });
}

#[cfg(unix)]
#[test]
fn navigation_through_a_workspace_symlink_uses_the_indexed_file() {
    let files = [
        ("src/lib.rt", "mod io;\nmod fmt;\n"),
        (
            "src/io.rt",
            "pub trait Write {}\nstruct Sink;\nimpl Write for Sink {}\n",
        ),
        (
            "src/fmt.rt",
            "pub trait Write {}\nstruct Buffer;\nimpl Write for Buffer {}\n",
        ),
    ];
    with_indexed_files(&files, |server| {
        let workspace = &server.known_workspaces()[0];
        std::os::unix::fs::symlink("src/io.rt", workspace.root.join("alias.rt")).expect("alias");
        // Rattle module links are resolver inputs. Adding one invalidates the old graph.
        generate_for_command_line(server, &workspace.repository_id, &["alias.rt".into()]);
        let answers = navigation_answers(server, &json!({"path":"alias.rt","line":1,"column":12}));
        for (tool, answer) in answers {
            let lines: &[u64] = match tool {
                "go_to_definition" | "find_declarations" => &[1],
                "find_implementations" => &[3],
                "find_references" => &[1, 3],
                _ => continue,
            };
            let rows = answer["matches"].as_array().expect("matches");
            assert_eq!(rows.len(), lines.len(), "{tool}: {answer}");
            for (row, &line) in rows.iter().zip(lines) {
                assert_eq!(row["path"], "src/io.rt", "{tool}");
                assert_eq!(row["line"], line, "{tool}");
                assert_eq!(row["precision"], "precise", "{tool}");
            }
        }
    });
}

#[test]
fn rattle_navigation_follows_program_imports_but_not_proof_text() {
    let path = "src/lib.rt";
    let source = "mod ledger;\n\
                  use ledger::post as record;\n\
                  ghost { from specs.Ledger use post };\n\
                  pub fn run()\n\
                  requires { post() } ensures { record() }\n\
                  {\n\
                      prove! { post() };\n\
                      record();\n\
                      missing::post();\n\
                  }\n";
    let files = [
        (path, source),
        ("src/ledger.rt", "pub fn post() {}\n"),
        ("src/lib.rs", "pub fn post() {}\n"),
    ];
    with_indexed_files(&files, |server| {
        let at = |line, name| json!({"path": path, "line": line, "column": column_of(source, line, name)});
        let answers = navigation_answers(server, &at(8, "record"));
        let matches = |tool| {
            answers
                .iter()
                .find(|(name, _)| *name == tool)
                .expect("navigation answer")
                .1["matches"]
                .as_array()
                .expect("navigation matches")
        };
        let definitions = matches("go_to_definition");
        assert_eq!(definitions.len(), 1);
        assert_eq!(definitions[0]["path"], "src/ledger.rt");
        assert_eq!(definitions[0]["precision"], "precise");
        let mut references = matches("find_references")
            .iter()
            .map(|hit| {
                (
                    hit["path"].as_str().expect("path"),
                    hit["line"].as_u64().expect("line"),
                    hit["column"].as_u64().expect("column"),
                )
            })
            .collect::<Vec<_>>();
        references.sort_unstable();
        assert_eq!(
            references,
            [
                ("src/ledger.rt", 1, 8),
                (path, 2, 13),
                (path, 2, 21),
                (path, 8, 1)
            ]
        );
        let callers = matches("incoming_calls");
        assert_eq!(callers.len(), 1);
        assert_eq!(callers[0]["source_symbol"], "run");
        assert_eq!(callers[0]["call_line"], 8);
        let run = navigation_answers(server, &at(4, "run"));
        let calls = run
            .iter()
            .find(|(name, _)| *name == "outgoing_calls")
            .expect("outgoing calls")
            .1["matches"]
            .as_array()
            .expect("call matches");
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0]["target_symbol"], "post");
        assert_eq!(calls[0]["call_line"], 8);
        for (line, name) in [
            (3, "post"),
            (5, "post"),
            (5, "record"),
            (7, "post"),
            (9, "post"),
        ] {
            for (tool, answer) in navigation_answers(server, &at(line, name)) {
                assert_eq!(
                    answer["matches"],
                    json!([]),
                    "{tool} at {line}:{name}: {answer}"
                );
            }
        }
    });
}

#[test]
fn rattle_contract_coverage_belongs_to_the_parameter_not_its_shadow() {
    let path = "lib.rt";
    let source = "fn pick(x: u8)\n\
                  requires x { x < 10 }\n\
                  ensures { let value = x in result ≡ value }\n\
                  { let x = x; use_it(x); }\n";
    with_indexed_files(&[(path, source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let hits = runtime
            .block_on(
                server.search_text(Parameters(crate::mcp::types::SearchTextParams {
                    query: "x".into(),
                    ..Default::default()
                })),
            )
            .expect("contract search")
            .0;
        let label = hits
            .matches
            .iter()
            .find(|hit| hit.line == 2 && hit.column == 10)
            .expect("label");
        for question in [
            json!({"target": label.target_ref}),
            json!({"path":path, "line":2, "column":10}),
        ] {
            for (tool, answer) in navigation_answers(server, &question) {
                assert_eq!(answer["matches"], json!([]), "{tool}: {question}");
                assert_eq!(answer["target_selection"]["symbol_query"], "x");
            }
        }
        for (line, column, complete, expected) in [
            (1, 9, false, vec![(2, 14), (4, 11)]),
            (2, 14, false, vec![(2, 14), (4, 11)]),
            (4, 7, true, vec![(4, 21)]),
        ] {
            let refs = runtime
                .block_on(server.find_references(Parameters(FindReferencesParams {
                    path: Some(path.into()),
                    line: Some(line),
                    column: Some(column),
                    include_definition: Some(false),
                    ..Default::default()
                })))
                .expect("references")
                .0;
            let sites: Vec<_> = refs.matches.iter().map(|m| (m.line, m.column)).collect();
            assert_eq!(sites, expected, "at {line}:{column}");
            assert_eq!(refs.completeness.complete, complete, "at {line}:{column}");
        }
    });
}

#[test]
fn goose_and_rattle_unresolved_paths_suggest_matching_owners_when_available() {
    let path = "example.rt";
    let source = "fn run() { Queue::pop(); Alias::pop(); }";
    let queue = "pub struct Queue; impl Queue { pub fn pop() {} }";
    let wrapper = "namespace ui; fn pop() { backend::pop(); }";
    let backend = "namespace backend; fn pop() {}";
    let files = [
        (path, source),
        ("first.rt", queue),
        ("second.rt", queue),
        ("other.rt", "pub fn pop() {}"),
        ("example.rs", queue),
        ("ui.goose", wrapper),
        ("posix.goose", backend),
        ("windows.goose", backend),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        for (path, column, expected) in [
            (
                path,
                column_of(source, 1, "pop"),
                vec!["first.rt", "second.rt"],
            ),
            (
                path,
                source.rfind("pop").expect("alias") + 1,
                vec!["first.rt", "other.rt", "second.rt"],
            ),
            (
                "ui.goose",
                wrapper.rfind("pop").expect("backend call") + 1,
                vec!["posix.goose", "windows.goose"],
            ),
        ] {
            let cursor = json!({"path":path, "line":1, "column":column});
            for (tool, answer) in navigation_answers(server, &cursor) {
                if !matches!(tool, "go_to_definition" | "find_declarations") {
                    continue;
                }
                assert_eq!(answer["matches"], json!([]));
                assert_eq!(answer["error_code"], "UNRESOLVED_NAME");
                let action = &answer["next_actions"][0];
                assert_eq!(action["tool"], "search_symbol");
                let params = serde_json::from_value(action["arguments"].clone()).expect("lookup");
                let results = runtime
                    .block_on(server.search_symbol(Parameters(params)))
                    .expect("candidates")
                    .0;
                let mut paths: Vec<_> = results.matches.iter().map(|m| m.path.as_str()).collect();
                paths.sort_unstable();
                assert_eq!(paths, expected);
            }
        }
    });
}

#[test]
fn goose_implicit_block_parameters_have_no_source_declaration_or_shared_references() {
    use crate::mcp::types::{NavigationTargetSelectionStatus, SearchTextParams};

    let path = "main.goose";
    let source = "struct Conn { fd: i64, inbuf: i64 }
fn release<F>(entry: Conn&) { F(entry); }
fn twice<F>() { F(); F(); }
fn visit(entry: Conn&) {
    var it = 7;
    release(entry) { print(it.inbuf); };
    release(entry) { print(it.inbuf); };
    twice() { print(it); };
    print(it);
}
";
    with_indexed_files(&[(path, source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let hits = runtime
            .block_on(server.search_text(Parameters(SearchTextParams {
                query: "it.inbuf".into(),
                ..Default::default()
            })))
            .expect("two blocks")
            .0
            .matches;
        assert_eq!(hits.len(), 2);
        let at = |line, name| GoToDefinitionParams {
            path: Some(path.into()),
            line: Some(line),
            column: Some(column_of(source, line, name)),
            ..Default::default()
        };
        let definition = |params| {
            runtime
                .block_on(server.go_to_definition(Parameters(params)))
                .expect("definition")
                .0
        };
        for hit in hits {
            let copied = GoToDefinitionParams {
                target: Some(hit.target_ref.expect("issued text target")),
                ..Default::default()
            };
            for params in [at(hit.line, "it.inbuf"), copied] {
                let answer = definition(params);
                assert!(answer.matches.is_empty());
                assert!(answer.completeness.complete);
                let selection = answer.target_selection.expect("implicit binding");
                assert_eq!(
                    selection.status,
                    NavigationTargetSelectionStatus::ImplicitParameter
                );
                assert!(selection.selected_stable_symbol_id.is_none());
                let recovery = answer.recovery;
                assert_eq!(recovery.error_code.as_deref(), Some("IMPLICIT_PARAMETER"));
                let message = recovery.message.expect("diagnostic");
                assert!(message.contains("implicit block parameter"));
            }
        }
        let references = runtime
            .block_on(server.find_references(Parameters(FindReferencesParams {
                path: Some(path.into()),
                line: Some(6),
                column: Some(column_of(source, 6, "it.inbuf")),
                ..Default::default()
            })))
            .expect("no shared binding across blocks")
            .0;
        assert!(references.matches.is_empty());
        assert!(!references.completeness.complete);
        for (line, name, declared) in [(6, "inbuf", 1), (8, "it", 5), (9, "it", 5)] {
            let answer = definition(at(line, name));
            assert_eq!(answer.matches.len(), 1);
            let found = &answer.matches[0];
            assert_eq!(
                (found.line, found.column),
                (declared, column_of(source, declared, name))
            );
        }
        let print = definition(at(6, "print"));
        assert_eq!(
            print.recovery.error_code.as_deref(),
            Some("OUTSIDE_REPOSITORY")
        );
    });
}

#[test]
fn goose_generators_and_literal_text_do_not_navigate_to_the_enclosing_function() {
    let source = "struct Item { value: bool }
fn fields() {}
fn main() {
    const for <N, A> in fields<Item> { print(N); }
    fields();
    print(\"fields\"); // fields
    let pure = 9.0;
    print(square_root(pure));
}
extern pure fn square_root(x: f64) -> f64 = \"sqrt\";
extern \"lib\" { pure fn sample() -> f64; }
";
    with_indexed_files(&[("main.goose", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let hits = runtime
            .block_on(
                server.search_text(Parameters(crate::mcp::types::SearchTextParams {
                    query: "fields".into(),
                    ..Default::default()
                })),
            )
            .expect("generator, ordinary function and non-code hits")
            .0
            .matches;
        assert_eq!(hits.len(), 5);
        for hit in hits.into_iter().filter(|hit| hit.line >= 4) {
            for query in [
                json!({"target": hit.target_ref}),
                json!({"path": hit.path, "line": hit.line, "column": hit.column}),
            ] {
                let answer = &navigation_answers(server, &query)[0].1;
                if hit.line != 5 {
                    assert_eq!(answer["matches"], json!([]));
                    assert_eq!(answer["completeness"]["complete"], false);
                } else {
                    assert_eq!(answer["matches"][0]["line"], 2);
                    assert_eq!(answer["mode"], "precise");
                }
            }
        }
        for (line, name) in [(10, "pure"), (10, "extern"), (11, "pure"), (8, "pure")] {
            let query = json!({"path": "main.goose", "line": line, "column": column_of(source, line, name)});
            let answer = &navigation_answers(server, &query)[0].1;
            if line == 8 {
                assert_eq!(answer["matches"][0]["line"], 7);
            } else {
                assert_eq!(answer["matches"], json!([]));
            }
        }
    });
}

#[test]
fn goose_file_module_target_survives_a_leading_comment() {
    let files = [
        ("main.goose", "import stats.score;\nfn main() {}\n"),
        ("stats/score.goose", "// Copyright\nfn rank() {}\n"),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let definition = |params| {
            runtime
                .block_on(server.go_to_definition(Parameters(params)))
                .expect("module definition")
                .0
                .matches
        };
        let found = definition(GoToDefinitionParams {
            path: Some("main.goose".into()),
            line: Some(1),
            column: Some(14),
            ..Default::default()
        });
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].path, "stats/score.goose");
        let target = found[0].target_ref.clone().expect("file module");
        let copied = definition(GoToDefinitionParams {
            target: Some(target.clone()),
            ..Default::default()
        });
        assert_eq!(copied.len(), 1);
        assert_eq!(copied[0].symbol, "score");
        assert_eq!(copied[0].path, found[0].path);
        assert_eq!(copied[0].stable_symbol_id, found[0].stable_symbol_id);
        let refs = runtime
            .block_on(server.find_references(Parameters(FindReferencesParams {
                target: Some(target),
                include_definition: Some(false),
                ..Default::default()
            })))
            .expect("module imports")
            .0
            .matches;
        assert_eq!(refs.len(), 1);
        assert_eq!(refs[0].path, "main.goose");
        assert_eq!(refs[0].column, column_of(files[0].1, 1, "stats.score"));
    });
}

#[test]
fn goose_file_module_is_not_the_namespace_on_its_first_line() {
    let files = [
        (
            "main.goose",
            "import util from \"./lib\";\nfn main() { util::run(); }\n",
        ),
        (
            "lib/util.goose",
            "namespace util;\nimport .util_ext;\nfn run() {}\n",
        ),
        ("lib/util_ext.goose", "namespace util;\nfn other() {}\n"),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let definition = |params| {
            runtime
                .block_on(server.go_to_definition(Parameters(params)))
                .expect("module definition")
                .0
                .matches
        };
        let first = definition(GoToDefinitionParams {
            path: Some("main.goose".into()),
            line: Some(1),
            column: Some(8),
            ..Default::default()
        });
        assert_eq!(first.len(), 1);
        let copied = definition(GoToDefinitionParams {
            target: first[0].target_ref.clone(),
            ..Default::default()
        });
        assert_eq!(copied.len(), 1);
        assert_eq!(copied[0].path, "lib/util.goose");
        assert_eq!(copied[0].column, 1);
        assert!(first[0].stable_symbol_id.is_some());
        assert_eq!(copied[0].stable_symbol_id, first[0].stable_symbol_id);
        let ns = definition(GoToDefinitionParams {
            path: Some("main.goose".into()),
            line: Some(2),
            column: Some(13),
            ..Default::default()
        });
        assert_eq!(ns.len(), 2);
        let id = ns[0].stable_symbol_id.as_ref().expect("shared namespace");
        assert_ne!(Some(id), first[0].stable_symbol_id.as_ref());
        for row in ns.iter() {
            let follow = definition(GoToDefinitionParams {
                target: row.target_ref.clone(),
                ..Default::default()
            });
            assert_eq!(follow.len(), 2);
            assert!(
                follow
                    .iter()
                    .all(|m| m.stable_symbol_id.as_ref() == Some(id))
            );
            let refs = runtime
                .block_on(server.find_references(Parameters(FindReferencesParams {
                    target: row.target_ref.clone(),
                    include_definition: Some(false),
                    ..Default::default()
                })))
                .expect("namespace use, not the import")
                .0
                .matches;
            assert_eq!(refs.len(), 1);
            assert_eq!((refs[0].path.as_str(), refs[0].line), ("main.goose", 2));
        }
    });
}

#[test]
fn goose_same_line_overloads_keep_their_signatures_and_callers() {
    let math = concat!(
        "extern pure fn sqrt(x: f64) -> f64 = \"gs_sqrt\";            ",
        "extern pure fn sqrt(x: f32) -> f32 = \"gs_sqrtf\";\n",
    );
    let main = "import stdlib.math;
fn main() {
    let x: f32 = 2.25;
    print(sqrt(16.0), \" \", sqrt(x));
}
";
    let files = [("stdlib/math.goose", math), ("main.goose", main)];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let path_regex = Some("^stdlib/math[.]goose$".to_owned());
        let symbols = runtime
            .block_on(server.search_symbol(Parameters(SearchSymbolParams {
                query: "sqrt".into(),
                path_regex: path_regex.clone(),
                ..Default::default()
            })))
            .expect("search overloads")
            .0
            .matches;
        assert_eq!(symbols.len(), 2);
        assert_ne!(symbols[0].stable_symbol_id, symbols[1].stable_symbol_id);
        let names = runtime
            .block_on(
                server.search_text(Parameters(crate::mcp::types::SearchTextParams {
                    query: "sqrt(".into(),
                    path_regex,
                    ..Default::default()
                })),
            )
            .expect("search declaration names")
            .0
            .matches;
        assert_eq!(names.len(), 2);
        let overloads = [(1, 16, 11, "f64"), (60, 75, 28, "f32")];
        for (index, (start, name, call, width)) in overloads.into_iter().enumerate() {
            let symbol = &symbols[index];
            assert_eq!(symbol.column, Some(start));
            assert_eq!(
                symbol.signature,
                Some(format!("sqrt(x: {width}) -> {width}"))
            );
            assert_eq!(names[index].column, name);
            let at = |path: &str, line, column| GoToDefinitionParams {
                path: Some(path.to_owned()),
                line: Some(line),
                column: Some(column),
                ..Default::default()
            };
            for params in [
                GoToDefinitionParams {
                    target: symbol.target_ref.clone(),
                    ..Default::default()
                },
                GoToDefinitionParams {
                    target: names[index].target_ref.clone(),
                    ..Default::default()
                },
                at("stdlib/math.goose", 1, name),
                at("main.goose", 4, call),
            ] {
                let answer = runtime
                    .block_on(server.go_to_definition(Parameters(params)))
                    .expect("follow overload")
                    .0;
                assert_eq!(answer.matches.len(), 1);
                let row = &answer.matches[0];
                assert_eq!(
                    (row.path.as_str(), row.line, row.column),
                    ("stdlib/math.goose", 1, name)
                );
                assert_eq!(row.precision.as_deref(), Some("precise"));
                assert_eq!(row.signature, symbol.signature);
                assert_eq!(row.stable_symbol_id, symbol.stable_symbol_id);
                let selection = answer.target_selection.expect("selected overload");
                assert_eq!(selection.selected_stable_symbol_id, symbol.stable_symbol_id);
            }
            let references = runtime
                .block_on(server.find_references(Parameters(FindReferencesParams {
                    target: symbol.target_ref.clone(),
                    include_definition: Some(false),
                    ..Default::default()
                })))
                .expect("follow overload to its caller")
                .0
                .matches;
            assert_eq!(references.len(), 1);
            let row = &references[0];
            assert_eq!(
                (row.path.as_str(), row.line, row.column),
                ("main.goose", 4, call)
            );
            assert_eq!(row.precision.as_deref(), Some("precise"));
            assert_eq!(row.signature, symbol.signature);
            assert_eq!(row.stable_symbol_id, symbol.stable_symbol_id);
        }
    });
}

#[test]
fn goose_protocol_calls_are_possible_uses_of_each_driver() {
    let files = [
        (
            "protocol.goose",
            "namespace protocol;
enum Op { Check }
fn run<S>(s: S&) { s.step(Op.Check); }
",
        ),
        (
            "a.goose",
            "namespace a;
import protocol;
struct A {}
fn step(s: A&, op: protocol::Op) {}
fn main() { var a = A {}; protocol::run(a); }
",
        ),
        (
            "b.goose",
            "namespace b;
import protocol;
struct B {}
fn step(s: B&, op: protocol::Op) {}
fn main() { var b = B {}; protocol::run(b); }
",
        ),
    ];
    with_indexed_files(&files, |server| {
        for path in ["a.goose", "b.goose"] {
            let query = json!({"path": path, "line": 4, "column": 4});
            for (tool, answer) in navigation_answers(server, &query) {
                if matches!(tool, "find_references" | "incoming_calls") {
                    assert!(
                        answer["matches"]
                            .as_array()
                            .expect("driver uses")
                            .iter()
                            .any(|row| row["path"] == "protocol.goose" && row["line"] == 3),
                        "{path} {tool}: {}",
                        answer["matches"]
                    );
                    assert_eq!(answer["completeness"]["complete"], false, "{path} {tool}");
                }
            }
        }
    });
}

#[test]
fn goose_forwarded_members_require_confirmation_even_with_one_known_owner() {
    let files = [
        (
            "api.goose",
            "namespace api;
fn run<T, F: fn(T&) -> bool>() -> bool { var s = T { .. }; F(s) }
fn read<T>(s: T&) -> bool { return s.ready && s.flush(); }
",
        ),
        (
            "main.goose",
            "import api;
struct Session { ready: bool = true }
struct Other { ready: bool = false }
fn main() { assert(api::run<Session>() { s => api::read(s) && s.ready }); }
fn flush(s: Session&) -> bool { true }
fn flush(s: Other&) -> bool { false }
",
        ),
    ];
    with_indexed_files(&files, |server| {
        for (column, definition) in [(39, 2), (49, 5)] {
            let generic = json!({"path":"api.goose", "line":3, "column":column});
            for (tool, answer) in navigation_answers(server, &generic) {
                assert_eq!(answer["matches"], json!([]), "{tool}: {answer}");
                let choices = &answer["target_selection"];
                assert_eq!(choices["candidate_count"], 1, "{tool}: {answer}");
                assert_eq!(
                    choices["candidates"][0]["line"], definition,
                    "{tool}: {answer}"
                );
                assert_eq!(
                    answer["completeness"]["complete"], false,
                    "{tool}: {answer}"
                );
            }
        }
        let field = json!({"path":"main.goose", "line":2, "column":18, "include_definition":false});
        let refs = &navigation_answers(server, &field)[2].1;
        assert_eq!(refs["mode"], "precise_partial");
        assert_eq!(refs["matches"][0]["path"], "api.goose");
        assert_eq!(refs["matches"][0]["precision"], "heuristic");
        assert_eq!(refs["matches"][1]["path"], "main.goose");
        assert_eq!(refs["matches"][1]["precision"], "precise");

        let read = json!({"path":"api.goose", "line":3, "column":4});
        let outgoing = &navigation_answers(server, &read)[5].1;
        let call = &outgoing["matches"][0];
        assert_eq!(call["precision"], "heuristic");
        let follow = json!({"target":call["target_ref"]});
        let definition = &navigation_answers(server, &follow)[0].1;
        assert_eq!(definition["matches"][0]["path"], "main.goose");
        assert_eq!(definition["matches"][0]["line"], 5);
    });
}

#[test]
fn goose_observer_specializations_are_possible_calls_not_definite_uses() {
    let source = r#"struct Pause {}
struct ResetCut {}
fn phase(p: Pause&, label: const u8[:], n: i64) {}
fn phase(c: ResetCut&, label: const u8[:], n: i64) {}
fn publish<S>(observer: S&, p: Pause&) {
    phase(p, "ok", 0); observer.phase("copy", 0);
}
fn main() { var p = Pause {}; var c = ResetCut {}; publish(c, p); }
"#;
    with_indexed_files(&[("main.goose", source)], |server| {
        let at = |line, column| {
            let query = json!({"path": "main.goose", "line": line, "column": column, "include_definition": false});
            navigation_answers(server, &query)
                .into_iter()
                .collect::<BTreeMap<_, _>>()
        };
        let forward = at(6, 33);
        assert_eq!(forward["go_to_definition"]["matches"], json!([]));
        assert_eq!(
            forward["go_to_definition"]["target_selection"]["candidate_count"],
            2
        );

        // Both calls share a line and caller. Keep their source order and distinct precision.
        let pause = at(3, 4);
        for (tool, column) in [
            ("find_references", "column"),
            ("incoming_calls", "call_column"),
        ] {
            assert_eq!(pause[tool]["mode"], "precise_partial", "{tool}");
            let rows = pause[tool]["matches"].as_array().expect("Pause uses");
            assert_eq!(rows.len(), 2, "{tool}: {rows:?}");
            assert_eq!(rows[0][column], 5);
            assert_eq!(rows[0]["precision"], "precise");
            assert_eq!(rows[1][column], 33);
            assert_eq!(rows[1]["precision"], "heuristic");
        }
        let publish = at(5, 4);
        let outgoing = &publish["outgoing_calls"];
        assert_eq!(outgoing["mode"], "precise_partial");
        let calls = outgoing["matches"].as_array().expect("publish calls");
        assert_eq!(calls.len(), 3);
        assert_eq!(calls[0]["precision"], "precise");
        assert!(calls[1..].iter().all(|row| row["precision"] == "heuristic"));
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        for row in &calls[1..] {
            let definition = runtime
                .block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                    target: serde_json::from_value(row["target_ref"].clone()).expect("callee"),
                    ..Default::default()
                })))
                .expect("follow outgoing call")
                .0;
            assert_eq!(definition.matches.len(), 1);
            assert_eq!(row["line"], definition.matches[0].line);
        }

        let target = pause["go_to_definition"]["matches"][0]["target_ref"].clone();
        let impact = runtime
            .block_on(server.impact_bundle(Parameters(ImpactBundleParams {
                target: serde_json::from_value(target).expect("Pause definition"),
                ..Default::default()
            })))
            .expect("impact")
            .0;
        assert!(!impact.completeness.complete);
        assert_eq!(impact.references[1].precision.as_deref(), Some("heuristic"));
        assert_eq!(
            impact.incoming_calls[1].precision.as_deref(),
            Some("heuristic")
        );
    });
}

#[test]
fn goose_callback_patterns_and_payloads_remain_possible_references() {
    let source = r#"enum Done { Ready { value: i64 } }
fn poll() -> Done { Done.Ready { 1 } }
fn drive<F>() {
    match F() { Ready p => print(p.value) }
}
fn main() { drive(poll); }
"#;
    with_indexed_files(&[("main.goose", source)], |server| {
        for word in ["Ready", "value"] {
            let at = |line| {
                navigation_answers(
                    server,
                    &json!({
                        "path":"main.goose", "line":line, "column":column_of(source, line, word),
                        "include_definition":false
                    }),
                )
            };
            let forward = at(4);
            let definition = &forward[0].1;
            assert_eq!(definition["matches"], json!([]));
            assert_eq!(definition["target_selection"]["candidate_count"], 1);
            let reverse = at(1);
            let uses = &reverse[2].1;
            assert_eq!(uses["completeness"]["complete"], false);
            let sites = uses["matches"].as_array().expect("references");
            assert!(
                sites
                    .iter()
                    .any(|site| site["line"] == 4 && site["precision"] == "heuristic")
            );
            if word == "Ready" {
                assert!(
                    sites
                        .iter()
                        .any(|site| site["line"] == 2 && site["precision"] == "precise")
                );
            }
        }
    });
}

#[test]
fn goose_calls_with_type_arguments_link_only_the_invoked_name() {
    let source = "namespace math;
fn pick<T>(item: T) -> T { return item; }
fn demo(n: i32) {
    let callback = pick;
    let first = pick<i32>(n);
    let second = math::pick<i32>(n);
}
";
    with_indexed_files(&[("math.goose", source)], |server| {
        for (line, direction) in [(2, "incoming_calls"), (3, "outgoing_calls")] {
            let query = json!({"path":"math.goose", "line":line, "column":4});
            let answers: BTreeMap<_, _> = navigation_answers(server, &query).into_iter().collect();
            let calls = answers[direction]["matches"]
                .as_array()
                .expect("call sites");
            let sites: Vec<_> = calls
                .iter()
                .map(|row| (&row["call_line"], &row["call_column"]))
                .collect();
            assert_eq!(sites, [(&json!(5), &json!(17)), (&json!(6), &json!(24))]);
        }
    });
}

#[test]
fn generic_goose_arguments_keep_only_compatible_overloads() {
    let source = "struct Box<T> { value: T }
fn size(box: Box<bool>) -> u32 { return 1; }
fn size(box: Box<i32>) -> u32 { return size(box, 0); }
fn size(box: Box<i32>, pad: u32) -> u32 { return 4 + pad; }
fn measure<T>(item: Box<T>) -> u32 { return size(item); }
";
    with_indexed_files(&[("main.goose", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let hit = runtime
            .block_on(
                server.search_text(Parameters(crate::mcp::types::SearchTextParams {
                    query: "size(item)".into(),
                    ..Default::default()
                })),
            )
            .expect("generic call")
            .0
            .matches
            .remove(0);
        for query in [
            json!({"target": hit.target_ref}),
            json!({"path": hit.path, "line": hit.line, "column": hit.column}),
        ] {
            for (tool, answer) in navigation_answers(server, &query) {
                assert_eq!(answer["matches"], json!([]), "{tool}");
                let selection = &answer["target_selection"];
                assert_eq!(selection["candidate_count"], 2, "{tool}: {selection}");
                assert_eq!(selection["candidates"][0]["line"], 2, "{tool}");
                assert_eq!(selection["candidates"][1]["line"], 3, "{tool}");
                if tool == "go_to_definition" {
                    let actions = answer["next_actions"].as_array().expect("overload choices");
                    assert_eq!(actions.len(), 2);
                    for (action, line) in actions.iter().zip([2, 3]) {
                        let args = serde_json::from_value(action["arguments"].clone())
                            .expect("overload definition arguments");
                        let retry = runtime
                            .block_on(server.go_to_definition(Parameters(args)))
                            .expect("navigate to suggested overload")
                            .0;
                        assert_eq!(retry.matches.len(), 1, "{action}");
                        assert_eq!(retry.matches[0].line, line);
                    }
                }
            }
        }
    });
}

#[test]
fn symbol_targets_identify_php_properties_and_blade_templates() {
    let files = [
        (
            "composer.json",
            r#"{"autoload":{"psr-4":{"App\\":"app/"}}}"#,
        ),
        (
            "app/View/Components/Modal.php",
            r"<?php namespace App\View\Components; class Modal {}",
        ),
        (
            "app/Cart.php",
            "<?php\n#[Lazy]\nclass Cart {\n    public $total;\n    function total() { return $this->total; }\n}\nnew Cart();\n",
        ),
        (
            "app/Orders.php",
            "<?php class Orders { public function total() {} }",
        ),
        (
            "routes/web.php",
            "<?php Route::get('/', [Orders::class, 'total'])->name('total');",
        ),
        (
            "app/Provider.php",
            "<?php class Provider { function boot() {\n    Money::macro('showPrice', function () {});\n} }",
        ),
        ("app/Views.php", "<?php Blade::directive('icon', $render);"),
        (
            "resources/views/cart.blade.php",
            "@include('cart.summary')\n<span>@icon('cart')</span>\n    @yield('cart-title')\n<x-modal>\n</x-modal>\n<x-tip />\n@pushOnce('scripts')\n@endPushOnce\n",
        ),
        (
            "resources/views/components/tip.blade.php",
            "<b class=\"tip\" />",
        ),
        (
            "resources/views/cart/summary.blade.php",
            "<div>Summary</div>\n",
        ),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime should start");
        let hits = runtime
            .block_on(
                server.search_text(Parameters(crate::mcp::types::SearchTextParams {
                    query: "'total'".into(),
                    ..Default::default()
                })),
            )
            .expect("quoted action and route name")
            .0
            .matches;
        assert_eq!(hits.len(), 2);
        for (index, hit) in hits.into_iter().enumerate() {
            let result =
                runtime.block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                    target: hit.target_ref,
                    ..Default::default()
                })));
            let action = result.is_ok_and(|answer| {
                answer
                    .0
                    .matches
                    .iter()
                    .any(|m| m.path == "app/Orders.php" && m.symbol == "total")
            });
            assert_eq!(action, index == 0, "only the callable names a method");
        }
        let label = runtime
            .block_on(
                server.search_text(Parameters(crate::mcp::types::SearchTextParams {
                    query: "showPrice".into(),
                    ..Default::default()
                })),
            )
            .expect("macro name")
            .0;
        for (tool, answer) in
            navigation_answers(server, &json!({"target": label.matches[0].target_ref}))
        {
            assert_eq!(answer["target_selection"]["status"], "unresolved", "{tool}");
            assert_eq!(answer["matches"], json!([]), "{tool}");
        }
        for (name, path, line) in [
            ("Cart", "app/Cart.php", 7),
            ("$total", "app/Cart.php", 5),
            ("cart.summary", "resources/views/cart.blade.php", 1),
            ("tip", "resources/views/cart.blade.php", 6),
            ("components.tip", "resources/views/cart.blade.php", 6),
        ] {
            let search = SearchSymbolParams {
                query: name.to_owned(),
                ..Default::default()
            };
            let found = runtime
                .block_on(server.search_symbol(Parameters(search)))
                .expect("search should succeed")
                .0;
            let target = found
                .matches
                .iter()
                .find(|row| {
                    row.symbol == name && (name != "tip" || row.path.ends_with("/tip.blade.php"))
                })
                .expect("the outline contains the symbol");
            let params = FindReferencesParams {
                target: target.target_ref.clone(),
                include_definition: Some(false),
                ..Default::default()
            };
            let references = runtime
                .block_on(server.find_references(Parameters(params)))
                .expect("the result should identify the indexed declaration")
                .0;
            assert_eq!(references.matches.len(), 1, "{name}");
            let usage = &references.matches[0];
            assert_eq!((usage.path.as_str(), usage.line), (path, line));
            assert_eq!(usage.precision.as_deref(), Some("precise"));
        }
        let section = runtime
            .block_on(server.search_symbol(Parameters(SearchSymbolParams {
                query: "cart-title".to_owned(),
                ..Default::default()
            })))
            .expect("find section")
            .0
            .matches
            .remove(0);
        assert_eq!(section.column, Some(13));
        for (tool, result) in navigation_answers(server, &json!({"target":section.target_ref})) {
            if matches!(tool, "go_to_definition" | "find_declarations") {
                assert_eq!(result["matches"][0]["column"], 13, "{tool}");
            }
        }
        for (query, count, path) in [
            ("@icon", 1, "app/Views.php"),
            ("icon", 1, "app/Views.php"),
            ("cart.summary", 1, "resources/views/cart/summary.blade.php"),
            ("<x-modal", 1, "app/View/Components/Modal.php"),
            ("</x-modal", 1, "app/View/Components/Modal.php"),
            ("x-modal", 2, "app/View/Components/Modal.php"),
        ] {
            let params = crate::mcp::types::SearchTextParams {
                query: query.to_owned(),
                path_regex: Some("^resources/views/".to_owned()),
                ..Default::default()
            };
            let hits = runtime
                .block_on(server.search_text(Parameters(params)))
                .expect("search directive or component")
                .0
                .matches;
            assert_eq!(hits.len(), count, "{query}");
            for hit in hits {
                let params = GoToDefinitionParams {
                    target: hit.target_ref,
                    ..Default::default()
                };
                let definition = runtime
                    .block_on(server.go_to_definition(Parameters(params)))
                    .expect("follow the template hit")
                    .0;
                assert_eq!(definition.matches.len(), 1, "{query}");
                assert_eq!(definition.matches[0].path, path);
            }
        }
        let hit = runtime
            .block_on(
                server.search_text(Parameters(crate::mcp::types::SearchTextParams {
                    query: "scripts".into(),
                    ..Default::default()
                })),
            )
            .expect("stack key")
            .0
            .matches
            .remove(0);
        for params in [
            GoToDefinitionParams {
                target: hit.target_ref,
                ..Default::default()
            },
            GoToDefinitionParams {
                path: Some(hit.path),
                line: Some(hit.line),
                column: Some(hit.column),
                ..Default::default()
            },
        ] {
            let answer = runtime
                .block_on(server.go_to_definition(Parameters(params)))
                .expect("stack key is not a declaration of the enclosing view")
                .0;
            assert!(answer.matches.is_empty());
            assert!(!answer.completeness.complete);
        }
    });
}

#[test]
fn blade_literal_hits_do_not_identify_the_view_or_a_namesake() {
    use crate::mcp::types::{NavigationTargetSelectionStatus, SearchTextParams};

    let view = "resources/views/products/view.blade.php";
    let component = "shop/views/components/breadcrumbs/index.blade.php";
    let files = [
        ("composer.json", "{}"),
        ("app/Nav.php", "<?php function breadcrumbs() {}"),
        (
            "shop/Provider.php",
            "<?php class Provider { function boot() { $this->loadViewsFrom(__DIR__.'/views', 'shop'); } }",
        ),
        (component, "<nav />"),
        (
            view,
            r#"    @if ((core()->getConfigData('general.general.breadcrumbs.shop')))
            <x-shop::breadcrumbs />
    @endif
    {{ $settings["breadcrumbs"] }}
    @foreach ($items as $item)
        @lang($item['breadcrumbs'])
    @endforeach"#,
        ),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let hits = runtime
            .block_on(server.search_text(Parameters(SearchTextParams {
                query: "breadcrumbs".into(),
                path_regex: Some("products/view[.]blade[.]php$".into()),
                ..Default::default()
            })))
            .expect("search the product view")
            .0
            .matches;
        assert_eq!(hits.len(), 4);
        let definition = |params| {
            runtime
                .block_on(server.go_to_definition(Parameters(params)))
                .expect("resolve the selected occurrence")
                .0
        };
        let binding = definition(GoToDefinitionParams {
            path: Some(view.into()),
            line: Some(6),
            column: Some(16),
            ..Default::default()
        });
        assert_eq!(binding.matches.len(), 1);
        assert_eq!(binding.matches[0].line, 5);
        for hit in hits {
            let follow = GoToDefinitionParams {
                target: Some(hit.target_ref.expect("issued text target")),
                ..Default::default()
            };
            let cursor = GoToDefinitionParams {
                symbol: Some("breadcrumbs".into()),
                path: Some(hit.path),
                line: Some(hit.line),
                column: Some(hit.column),
                ..Default::default()
            };
            for params in [follow, cursor] {
                let answer = definition(params);
                if hit.line == 2 {
                    assert_eq!(answer.mode, NavigationMode::Precise);
                    assert_eq!(answer.matches.len(), 1);
                    let tag = &answer.matches[0];
                    assert_eq!((tag.path.as_str(), tag.line, tag.column), (component, 1, 1));
                } else {
                    assert!(answer.matches.is_empty());
                    assert!(!answer.completeness.complete);
                    let selection = answer.target_selection.expect("unresolved literal");
                    assert_eq!(
                        selection.status,
                        NavigationTargetSelectionStatus::Unresolved
                    );
                    assert_eq!(selection.symbol_query, "breadcrumbs");
                    assert!(selection.selected_stable_symbol_id.is_none());
                }
            }
        }
        let module = definition(GoToDefinitionParams {
            symbol: Some("products.view".into()),
            ..Default::default()
        });
        assert_eq!(module.mode, NavigationMode::Precise);
        assert_eq!(module.matches.len(), 1);
        let file = &module.matches[0];
        assert_eq!((file.path.as_str(), file.line, file.column), (view, 1, 1));
    });
}

#[test]
fn shorthand_reference_targets_preserve_the_selected_declaration() {
    let source = "struct Globals {\n    durable: bool\n}\nfn config() -> Globals {\n    let durable = true\n    Globals { durable }\n}\n";
    with_indexed_files(&[("main.blood", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime should start");
        for line in [2, 5] {
            let params = FindReferencesParams {
                path: Some("main.blood".to_owned()),
                line: Some(line),
                column: Some(column_of(source, line, "durable")),
                include_definition: Some(false),
                ..Default::default()
            };
            let references = runtime
                .block_on(server.find_references(Parameters(params)))
                .expect("references")
                .0;
            assert_eq!(references.matches.len(), 1);
            let shared = &references.matches[0];
            assert_eq!((shared.line, shared.column), (6, 15));
            let params = GoToDefinitionParams {
                target: shared.target_ref.clone(),
                ..Default::default()
            };
            let definition = runtime
                .block_on(server.go_to_definition(Parameters(params)))
                .expect("follow shorthand")
                .0;
            assert_eq!(definition.matches.len(), 1);
            assert_eq!(definition.matches[0].line, line);
            let impact = runtime
                .block_on(server.impact_bundle(Parameters(ImpactBundleParams {
                    target: definition.matches[0].target_ref.clone(),
                    ..Default::default()
                })))
                .expect("inspect the selected declaration")
                .0;
            assert_eq!(impact.symbols.len(), 1);
            assert_eq!(
                impact.symbols[0].kind,
                if line == 2 { "field" } else { "variable" }
            );
        }
    });
}

#[test]
fn blood_native_search_follows_only_explicit_service_aliases_on_the_page() {
    let source = r#"namespace demo;
pub fn copy() {}
pub extern service Sys {
    fn copy() -> i32 = "native_copy";
}
pub service Fake { fn text() -> str = "not_native"; }
"#;
    with_indexed_files(
        &[
            ("src/api.blood", source),
            (
                "native/io.c",
                "int native_copy(void);\nint native_copy_alt(void);\n",
            ),
        ],
        |server| {
            let runtime = tokio::runtime::Runtime::new().expect("runtime");
            let search =
                |query: &str, limit| {
                    let result = runtime
                        .block_on(server.search_symbol(Parameters(SearchSymbolParams {
                            query: query.to_owned(),
                            limit,
                            path_regex: Some("^src/".to_owned()),
                            ..Default::default()
                        })))
                        .expect("search")
                        .0;
                    assert!(!result.matches.is_empty());
                    result.recovery.next_actions.into_iter().find_map(|action| {
                        match action.target {
                            crate::mcp::types::NextActionTarget::SearchText(params) => Some(params),
                            _ => None,
                        }
                    })
                };
            for query in ["copy", "Sys.copy", "demo.Sys.copy"] {
                let params = search(query, None).expect("native follow-up");
                assert_eq!(
                    params.repository_id,
                    Some(server.known_workspaces().remove(0).repository_id)
                );
                let hits = runtime
                    .block_on(server.search_text(Parameters(params)))
                    .expect("replay")
                    .0
                    .matches;
                assert_eq!(hits.len(), 2);
                assert!(
                    hits.iter()
                        .any(|hit| hit.path == "native/io.c" && hit.line == 1)
                );
            }
            assert!(search("copy", Some(1)).is_none());
            assert!(search("Sys.cop", None).is_none());
            assert!(search("Fake.text", None).is_none());
        },
    );
}

#[test]
fn blood_variant_patterns_are_references_but_only_constructors_are_calls() {
    let source = r#"namespace demo
enum Color { Index(u8), Other }
fn map(c: Color) -> Color {
    match c {
        .Index(i) if i > 0 => .Index(i)
        _ => Color.Index(0)
    }
}
fn indexed(c: Color) -> bool { c is .Index(_) }
"#;
    with_indexed_files(&[("colors.blood", source)], |server| {
        let query =
            json!({"path":"colors.blood", "line":2, "column":14, "include_definition":false});
        let answers = navigation_answers(server, &query);
        let refs = answers[2].1["matches"].as_array().expect("variant uses");
        assert_eq!(refs.len(), 4, "{refs:?}");
        let caller = json!({"path":"colors.blood", "line":3, "column":4});
        let outgoing = navigation_answers(server, &caller);
        for answer in [&answers[4].1, &outgoing[5].1] {
            let calls = answer["matches"].as_array().expect("constructor calls");
            let sites = calls
                .iter()
                .map(|row| (&row["call_line"], &row["call_column"]))
                .collect::<Vec<_>>();
            assert_eq!(sites, [(&json!(5), &json!(32)), (&json!(6), &json!(20))]);
        }
    });
}

#[test]
fn blood_test_titles_own_their_outgoing_calls() {
    let source = r#"namespace demo
fn check() {}
test "check twice" {
    check()
    check()
}
prop "check once" { check() }
"#;
    with_indexed_files(&[("demo_tests.blood", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let incoming = runtime
            .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                symbol: Some("check".into()),
                ..Default::default()
            })))
            .expect("check callers")
            .0;
        assert_eq!(incoming.matches.len(), 3);
        for (line, sites) in [(3, &[4, 5][..]), (7, &[7][..])] {
            let caller = incoming
                .matches
                .iter()
                .find(|m| m.line == line)
                .expect("test");
            let outgoing = runtime
                .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                    target: caller.target_ref.clone(),
                    ..Default::default()
                })))
                .expect("calls from the test")
                .0;
            assert_eq!(outgoing.mode, NavigationMode::Precise);
            let calls: Vec<_> = outgoing
                .matches
                .iter()
                .filter_map(|m| m.call_line)
                .collect();
            assert_eq!(calls, sites);
        }
    });
}

#[test]
fn blood_exports_offer_native_text_evidence_without_inventing_call_edges() {
    let source = "namespace api\n@export(\"ffi_read\")\npub fn read() {}\npub fn libs() {}\n";
    with_indexed_files(
        &[
            ("api.blood", source),
            ("package.blood", "Package { libs: [] }\n"),
            ("tests/read.c", "void check(void) { ffi_read(); }\n"),
        ],
        |server| {
            for line in [3, 4] {
                let question = json!({"path":"api.blood", "line":line, "column":8});
                for (tool, answer) in navigation_answers(server, &question) {
                    if tool == "incoming_calls" {
                        assert_eq!(answer["matches"], json!([]));
                        assert_eq!(
                            answer["next_actions"][0]["arguments"]["query"] == "ffi_read",
                            line == 3,
                            "{answer}"
                        );
                    }
                }
            }
            let question = json!({"path":"package.blood", "line":1, "column":11});
            for (tool, answer) in navigation_answers(server, &question) {
                if matches!(tool, "go_to_definition" | "find_references") {
                    assert_eq!(answer["matches"], json!([]), "{tool}");
                    assert_eq!(answer["target_selection"]["symbol_query"], "libs");
                }
            }
        },
    );
}

#[test]
fn blood_attribute_keys_never_select_the_enum_or_a_previous_variant() {
    use crate::mcp::types::{NavigationTargetSelectionStatus, SearchTextParams};

    let derive = "namespace blood;
pub struct TokenAttrs { pub spell: str }
@deriver(blood.derive_tokens, attrs: blood.TokenAttrs)
pub trait Tokens { }
pub fn derive_tokens() { }
pub trait Extras { }
";
    let kinds = r#"namespace blood;
@derive(blood.Tokens)
pub enum ContextWord {
    @blood.Tokens(spell: "in") In
    @blood.Tokens(spell: "where") Where
    @blood.Extras(spell: "from") From
}
fn previous() -> ContextWord { ContextWord.In }
"#;
    let files = [("derive.blood", derive), ("kinds.blood", kinds)];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let search = SearchTextParams {
            query: "spell".to_owned(),
            ..Default::default()
        };
        let hits = runtime
            .block_on(server.search_text(Parameters(search)))
            .expect("search for the attribute keys")
            .0
            .matches;
        for line in [5, 6] {
            let hit = hits
                .iter()
                .find(|hit| hit.path == "kinds.blood" && (hit.line, hit.column) == (line, 19))
                .expect("key in the variant attribute");
            let direct = FindReferencesParams {
                path: Some(hit.path.clone()),
                line: Some(line),
                column: Some(19),
                include_definition: Some(true),
                ..Default::default()
            };
            let replay = FindReferencesParams {
                target: hit.target_ref.clone(),
                include_definition: Some(true),
                ..Default::default()
            };
            for params in [direct, replay] {
                let answer = runtime
                    .block_on(server.find_references(Parameters(params)))
                    .expect("follow the attribute key")
                    .0;
                if line == 5 {
                    let places = answer
                        .matches
                        .iter()
                        .map(|row| (row.path.as_str(), row.line, row.column));
                    assert_eq!(
                        places.collect::<Vec<_>>(),
                        [
                            ("derive.blood", 2, 29),
                            ("kinds.blood", 4, 19),
                            ("kinds.blood", 5, 19),
                        ]
                    );
                } else {
                    assert!(answer.matches.is_empty());
                    let selection = answer.target_selection.expect("no schema for Extras");
                    assert_eq!(
                        selection.status,
                        NavigationTargetSelectionStatus::Unresolved
                    );
                    assert_eq!(selection.symbol_query, "spell");
                }
            }
        }
    });
}

#[test]
fn blood_unresolved_chained_members_do_not_select_the_caller() {
    use crate::mcp::types::{NavigationTargetSelectionStatus, SearchTextParams};

    let source = "fn span(v: simd<u8, 32>) -> u32 {
    let four = std.simd.u8x32.splat(0xF0)
    ((v & four) == four).bitmask().popcount() + (v == v).bitmask().popcount()
}
fn caller(v: simd<u8, 32>) -> u32 { span(v) }
enum Draw { Picture(u32), Empty }
fn draw() -> Draw { .Picture(1) }
";
    with_indexed_files(&[("main.blood", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        for (query, expected) in [(".Picture(", vec![6]), (".popcount(", vec![])] {
            let result = runtime
                .block_on(server.search_text(Parameters(SearchTextParams {
                    query: query.to_owned(),
                    ..Default::default()
                })))
                .expect("search from the dot")
                .0;
            assert!(!result.matches.is_empty());
            for hit in result.matches {
                let definitions = runtime
                    .block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                        target: hit.target_ref,
                        ..Default::default()
                    })))
                    .expect("follow the member, not its enclosing function")
                    .0;
                assert_eq!(
                    definitions
                        .matches
                        .iter()
                        .map(|m| m.line)
                        .collect::<Vec<_>>(),
                    expected
                );
            }
        }
        for (name, columns) in [("popcount", [36, 68]), ("four", [11, 20])] {
            let hits = runtime
                .block_on(server.search_text(Parameters(SearchTextParams {
                    query: name.to_owned(),
                    ..Default::default()
                })))
                .expect("find both occurrences")
                .0
                .matches;
            for column in columns {
                let target = hits
                    .iter()
                    .find(|hit| (hit.line, hit.column) == (3, column))
                    .and_then(|hit| hit.target_ref.as_ref())
                    .expect("target for this occurrence");
                let direct = json!({"path": "main.blood", "line": 3, "column": column});
                let mut named = direct.clone();
                named["symbol"] = json!(name);
                for question in [json!({"target": target}), direct, named] {
                    let params = serde_json::from_value(question.clone()).expect("definition");
                    let definition = runtime
                        .block_on(server.go_to_definition(Parameters(params)))
                        .expect("resolve the exact token")
                        .0;
                    if name == "four" {
                        assert_eq!(definition.mode, NavigationMode::Precise);
                        assert_eq!(definition.matches.len(), 1);
                        let row = &definition.matches[0];
                        assert_eq!((row.line, row.column), (2, 9));
                        continue;
                    }
                    let params = serde_json::from_value(question).expect("references");
                    let references = runtime
                        .block_on(server.find_references(Parameters(params)))
                        .expect("do not return calls to span")
                        .0;
                    assert!(definition.matches.is_empty());
                    assert!(references.matches.is_empty());
                    for selection in [definition.target_selection, references.target_selection] {
                        let selection = selection.expect("unresolved member");
                        assert_eq!(
                            selection.status,
                            NavigationTargetSelectionStatus::Unresolved
                        );
                        assert_eq!(selection.symbol_query, name);
                    }
                }
            }
        }
    });
}

#[test]
fn blood_let_shorthand_search_targets_distinguish_the_field_and_each_local() {
    let source = r#"struct Handle { parent_fd: str, leaf: str }
fn close(move fd: str) {}
fn finish(first: Handle, second: Option<Handle>) {
    if first.parent_fd == "" { return }
    let .Some(h) = second else {
        let Handle { parent_fd, .. } = first
        close(move parent_fd)
        return
    }
    let Handle { parent_fd, leaf } = h
    defer close(move parent_fd)
    if parent_fd == leaf { return }
    let _ = parent_fd.len()
}
"#;
    with_indexed_files(&[("main.blood", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let hit = runtime
            .block_on(
                server.search_text(Parameters(crate::mcp::types::SearchTextParams {
                    query: " parent_fd.len()".into(),
                    ..Default::default()
                })),
            )
            .expect("match with leading whitespace")
            .0
            .matches
            .remove(0);
        let local = runtime
            .block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                target: hit.target_ref,
                ..Default::default()
            })))
            .expect("binding, not enclosing function")
            .0;
        assert_eq!(local.matches[0].line, 10);
        let search = crate::mcp::types::SearchTextParams {
            query: "parent_fd".to_owned(),
            ..Default::default()
        };
        let hits = runtime
            .block_on(server.search_text(Parameters(search)))
            .expect("find field and bindings")
            .0
            .matches;
        // A search hit on either shorthand selects the field, not the local it defines.
        for (declared, uses) in [
            ((1, 17), &[(4, 14), (6, 22), (10, 18)][..]),
            ((6, 22), &[(7, 20)][..]),
            ((10, 18), &[(11, 22), (12, 8), (13, 13)][..]),
        ] {
            for &site in uses {
                let hit = hits
                    .iter()
                    .find(|hit| (hit.line, hit.column) == site)
                    .expect("text hit");
                let definition = runtime
                    .block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                        target: hit.target_ref.clone(),
                        ..Default::default()
                    })))
                    .expect("follow the search target")
                    .0;
                assert_eq!(definition.mode, NavigationMode::Precise, "{site:?}");
                assert_eq!(definition.matches.len(), 1, "{site:?}");
                let row = &definition.matches[0];
                assert_eq!((row.line, row.column), declared, "{site:?}");
                let references = runtime
                    .block_on(server.find_references(Parameters(FindReferencesParams {
                        target: row.target_ref.clone(),
                        include_definition: Some(false),
                        ..Default::default()
                    })))
                    .expect("follow the selected definition")
                    .0;
                let places = references.matches.iter().map(|row| (row.line, row.column));
                assert_eq!(places.collect::<Vec<_>>(), uses, "{site:?}");
            }
        }
    });
}

#[test]
fn blood_nested_match_shorthand_keeps_the_local_and_field_separate() {
    let source = r#"struct Error { que: str }
fn importa(move item: Result<u64, Error>) fails { Error } {
    match move item {
        .Ok(_) => {}
        .Err(Error { que }) => {
            let motivo = "$que"
            fail Error { que: motivo }
        }
    }
}
"#;
    with_indexed_files(&[("main.blood", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        for (line, declared, uses) in [
            (6, (5, 22), &[(6, 28)][..]),
            (7, (1, 16), &[(5, 22), (7, 26)][..]),
        ] {
            let definition = runtime
                .block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                    path: Some("main.blood".to_owned()),
                    line: Some(line),
                    column: Some(column_of(source, line, "que")),
                    ..Default::default()
                })))
                .expect("resolve interpolation or field label")
                .0;
            assert_eq!(definition.mode, NavigationMode::Precise);
            assert_eq!(definition.matches.len(), 1);
            let row = &definition.matches[0];
            assert_eq!((row.line, row.column), declared);
            let references = runtime
                .block_on(server.find_references(Parameters(FindReferencesParams {
                    target: row.target_ref.clone(),
                    include_definition: Some(false),
                    ..Default::default()
                })))
                .expect("follow the selected definition")
                .0;
            let places = references.matches.iter().map(|row| (row.line, row.column));
            assert_eq!(places.collect::<Vec<_>>(), uses);
        }
    });
}

#[test]
fn blood_escaped_quotes_and_delimiters_do_not_select_the_enclosing_function() {
    use crate::mcp::types::{NavigationTargetSelectionStatus, SearchTextParams};

    let source = r#"pub fn with_source(out: str, source: str) {
    out.push("\"source\":\"")
    out.push(source)
    out.push("\"}")
}
fn send(s: str) { with_source(s, s) }
fn ready(a: bool, b: bool) -> bool { a || b }
fn check() { try { send("ok")? } catch { Error { .. } => return } }
fn execute(s: str) needs { Console } fails { Error } { send(s) }
struct Pull { id: i32 }
fn load(data: str) { decode<Vec<Pull>>(data) }
fn tenths(v: i32, unit: str) -> str { "${v/10}.${v%10} $v° $v$unit" }
fn unpack() { let (_,_,next) = bounds(); use_next(next) }
fn pick(value: i32) -> i32 { match value { _ => value } }
fn banner(n: i32) -> str { "█▀▀▄\n" }
"#;
    with_indexed_files(&[("main.blood", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let hits = |query: &str| {
            runtime
                .block_on(server.search_text(Parameters(SearchTextParams {
                    query: query.into(),
                    ..Default::default()
                })))
                .expect("find delimiter")
                .0
                .matches
        };
        let mut tokens = hits("\"");
        assert_eq!(tokens.len(), 14);
        tokens.extend(hits("i32").into_iter().filter(|hit| hit.line == 12));
        tokens.extend(hits("str").into_iter().filter(|hit| hit.line == 12));
        for query in [
            "█▀▀▄",
            "|| b",
            "?",
            "..",
            "needs",
            "fails",
            "->",
            "> bool",
            "/10",
            "%10",
            "°",
            "(_,_,next)",
            "= bounds",
            ") = bounds",
            ", s)",
            ") }",
        ] {
            tokens.push(hits(query).remove(0));
        }
        for angle in ["<", ">"] {
            let brackets = hits(angle).into_iter().filter(|hit| hit.line == 11);
            let start = tokens.len();
            tokens.extend(brackets);
            assert_eq!(tokens.len() - start, 2);
        }
        let cursor = |line, column| GoToDefinitionParams {
            path: Some("main.blood".into()),
            line: Some(line),
            column: Some(column),
            ..Default::default()
        };
        let definition = |params| {
            runtime
                .block_on(server.go_to_definition(Parameters(params)))
                .expect("resolve the selected byte")
                .0
        };
        tokens.extend(hits("=>").into_iter().filter(|hit| hit.line == 14));
        let arm = hits("=> value").remove(0);
        let selected = definition(GoToDefinitionParams {
            target: arm.target_ref,
            ..Default::default()
        });
        assert_eq!(selected.matches[0].column, column_of(source, 14, "value:"));
        for hit in tokens {
            let target = hit.target_ref.expect("token target");
            for params in [
                cursor(hit.line, hit.column),
                GoToDefinitionParams {
                    target: Some(target.clone()),
                    ..Default::default()
                },
            ] {
                let answer = definition(params);
                assert!(answer.matches.is_empty(), "{}:{}", hit.line, hit.column);
                assert_eq!(
                    answer.target_selection.expect("token").status,
                    NavigationTargetSelectionStatus::Unresolved
                );
            }
            let impact = runtime
                .block_on(server.impact_bundle(Parameters(ImpactBundleParams {
                    target: Some(target),
                    ..Default::default()
                })))
                .expect("token has no callers")
                .0;
            assert!(impact.incoming_calls.is_empty());
            assert_eq!(
                impact.target_selection.expect("token").status,
                NavigationTargetSelectionStatus::Unresolved
            );
        }
        for (line, column, declaration) in [
            (3, 14, (1, 30)),
            (6, 19, (1, 8)),
            (11, 36, (10, 8)),
            (12, column_of(source, 12, "v/"), (12, 11)),
            (12, column_of(source, 12, "v%"), (12, 11)),
            (12, column_of(source, 12, "$v"), (12, 11)),
            (12, column_of(source, 12, "v°"), (12, 11)),
            (12, column_of(source, 12, "$unit"), (12, 19)),
            (
                13,
                column_of(source, 13, "next) }"),
                (13, column_of(source, 13, "next")),
            ),
        ] {
            let answer = definition(cursor(line, column));
            assert_eq!(answer.mode, NavigationMode::Precise);
            assert_eq!(
                (answer.matches[0].line, answer.matches[0].column),
                declaration
            );
        }
    });
}

#[test]
fn blood_catch_navigation_separates_shorthand_literal_and_interpolation() {
    use crate::mcp::types::{NavigationTargetSelectionStatus, SearchTextParams};

    let source = r#"namespace motor
struct Error { codigo: i32 }
fn atiende() -> str {
    try { fail Error { codigo: 1 } } catch {
        Error { codigo } => "{\"codigo\":$codigo,\"atiende\":true,\"ms\":\"${codigo}ms\"}"
    }
}
fn etiqueta() -> str { return "atiende" }
fn option() -> str { return "--atiende" }
fn limit(ch: u8) -> bool { return ch == '\\' || ch == 64 }
fn report() {
    // codigo appears in an error
    /// atiende reports errors
    if ready() { atiende() } else { return }
    for item in move items { consume(move item) }
}
fn retry() { send() catch { net.Error { kind: .UnknownCa, .. } => return } }
@budget(max_steps: 60000000)
fn unpack() { for _ in 0..3 { let _ = retry() } }
fn anchor(s: str) -> str { if s.ends_with("$") { return s }; "${s}$$" }
fn split(s: str) { s.find("?!") }
fn render(s: str) -> str { "${s.len()},${s}" }
fn percent(n: i32) -> str { "${n}%" }
"#;
    with_indexed_files(&[("main.blood", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let hits = runtime
            .block_on(server.search_text(Parameters(SearchTextParams {
                query: "codigo".to_owned(),
                ..Default::default()
            })))
            .expect("search for all three spellings in the catch arm")
            .0
            .matches;
        let cursor = |column| GoToDefinitionParams {
            path: Some("main.blood".to_owned()),
            line: Some(5),
            column: Some(column),
            ..Default::default()
        };
        let definition = |params| {
            runtime
                .block_on(server.go_to_definition(Parameters(params)))
                .expect("resolve catch arm")
                .0
        };
        // The shorthand refers to the field and defines the local used by `$codigo`.
        for (column, expected) in [(17, Some((2, 16))), (33, None), (43, Some((5, 17)))] {
            let target = hits
                .iter()
                .find(|hit| hit.line == 5 && hit.column == column)
                .and_then(|hit| hit.target_ref.clone())
                .expect("target at this occurrence");
            let follow = GoToDefinitionParams {
                target: Some(target),
                ..Default::default()
            };
            for params in [follow, cursor(column)] {
                let answer = definition(params);
                let places = answer.matches.iter().map(|row| (row.line, row.column));
                assert_eq!(places.collect::<Vec<_>>(), expected.as_slice(), "{column}");
                if expected.is_some() {
                    assert_eq!(answer.mode, NavigationMode::Precise);
                } else {
                    let selection = answer.target_selection.expect("unresolved key");
                    assert_eq!(
                        selection.status,
                        NavigationTargetSelectionStatus::Unresolved
                    );
                    assert_eq!(selection.symbol_query, "codigo");
                    assert_eq!(answer.mode, NavigationMode::HeuristicNoPrecise);
                }
            }
        }
        // Even a key matching a declared name is data. Punctuation can still select the body.
        let key = definition(cursor(column_of(source, 5, "atiende")));
        assert!(key.matches.is_empty());
        for (query, spelling) in [
            ("\"atiende\"", "atiende"),
            ("--atiende", "atiende"),
            ("64", "64"),
            (r"\\", r"'\\'"),
            ("codigo appears", "codigo"),
            ("atiende reports", "atiende"),
            ("else", "else"),
            ("return }", "return"),
            ("move items", "move"),
            ("move item)", "move"),
            ("UnknownCa", "UnknownCa"),
            ("@budget", "budget"),
            ("budget", "budget"),
            ("_ in", "_"),
            ("_ =", "_"),
            ("\"$\"", "$"),
            ("$$", "$$"),
            ("\"?!\"", "?!"),
            ("?!", "?!"),
            ("%", "%"),
            ("},${s}", "}"),
            ("{ atiende()", "{"),
            ("} else {", "}"),
        ] {
            let quoted = runtime
                .block_on(server.search_text(Parameters(SearchTextParams {
                    query: query.into(),
                    ..Default::default()
                })))
                .expect("quoted literal")
                .0
                .matches
                .remove(0);
            for params in [
                GoToDefinitionParams {
                    target: quoted.target_ref,
                    ..Default::default()
                },
                GoToDefinitionParams {
                    line: Some(quoted.line),
                    ..cursor(quoted.column)
                },
            ] {
                let literal = definition(params);
                assert!(literal.matches.is_empty(), "{query}");
                let selection = literal.target_selection.expect("literal");
                assert_eq!(selection.symbol_query, spelling);
            }
        }
        let colon = definition(cursor(column_of(source, 5, ":$codigo")));
        assert_eq!(colon.matches[0].symbol, "atiende");
        let end = definition(GoToDefinitionParams {
            line: Some(22),
            ..cursor(column_of(source, 22, "}\""))
        });
        assert_eq!((end.matches[0].line, end.matches[0].column), (22, 11));
        for query in ["$codigo", "${codigo}ms"] {
            let interpolation = runtime
                .block_on(server.search_text(Parameters(SearchTextParams {
                    query: query.into(),
                    ..Default::default()
                })))
                .expect("search including interpolation marker")
                .0
                .matches
                .remove(0);
            assert_eq!(interpolation.column, column_of(source, 5, query));
            for params in [
                cursor(interpolation.column),
                GoToDefinitionParams {
                    target: interpolation.target_ref,
                    ..Default::default()
                },
            ] {
                let binding = definition(params);
                assert_eq!(
                    (binding.matches[0].line, binding.matches[0].column),
                    (5, 17)
                );
            }
        }
    });
}

#[test]
fn rust_test_build_limits_definition_and_declaration_coverage() {
    let source = r#"mod other;
pub struct Conf;
impl Conf {
    #[cfg(not(test))]
    pub fn store(&self) {}
    pub fn load(&self) {}
}
struct Other; impl Other { fn check(&self) {} }
fn run(c: Conf) { c.store(); c.load(); }
#[cfg(test)]
mod tests {
    use super::Conf;
    impl Conf {
        pub fn store(&self) {}
        pub fn check(&self) {}
    }
    fn save(c: Conf) { c.store(); c.check(); }
}
"#;
    let files = [
        ("Cargo.toml", "[package]\nname = \"demo\"\n"),
        ("src/lib.rs", source),
        (
            "src/other.rs",
            "struct Conf; impl Conf { fn check(&self) {} }",
        ),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let search = crate::mcp::types::SearchTextParams {
            query: "store".to_owned(),
            ..Default::default()
        };
        let hits = runtime
            .block_on(server.search_text(Parameters(search)))
            .expect("store")
            .0
            .matches;
        let hit = hits
            .into_iter()
            .find(|hit| hit.line == 9)
            .expect("runtime call");
        let cursor = |line, name| {
            json!({
                "path": "src/lib.rs", "line": line, "column": column_of(source, line, name),
            })
        };
        for mut request in [
            cursor(9, "store"),
            json!({"target": hit.target_ref.expect("text target")}),
        ] {
            for mode in ["compact", "full"] {
                request["response_mode"] = json!(mode);
                let definition =
                    serde_json::from_value(request.clone()).expect("definition params");
                let declaration =
                    serde_json::from_value(request.clone()).expect("declaration params");
                let def = runtime
                    .block_on(server.go_to_definition(Parameters(definition)))
                    .expect("definition");
                let decl = runtime
                    .block_on(server.find_declarations(Parameters(declaration)))
                    .expect("declaration");
                for answer in [json!(def.0), json!(decl.0)] {
                    assert_eq!(answer["matches"].as_array().expect("rows").len(), 1);
                    assert_eq!(answer["matches"][0]["line"], 14);
                    assert_eq!(answer["matches"][0]["precision"], "precise_partial");
                    assert_eq!(answer["mode"], "precise_partial");
                    assert_eq!(answer["completeness"]["complete"], false);
                    assert_eq!(
                        answer["completeness"]["incomplete_reasons"],
                        json!(["navigation_partial_coverage"])
                    );
                    let hint = answer["correction_hint"].as_str().expect("build caveat");
                    assert!(hint.contains("cfg(test)") && hint.contains("src/lib.rs:5"));
                    let action = &answer["next_actions"][0];
                    assert_eq!(action["tool"], "search_symbol");
                    assert_eq!(action["arguments"]["query"], "store");
                    assert_eq!(action["arguments"]["path_class"], "runtime");
                    assert_eq!(action["arguments"]["path_regex"], r"^src/lib\.rs$");
                    if mode == "full" {
                        let metadata = &answer["metadata"];
                        assert_eq!(metadata["precision"], answer["mode"]);
                        assert_eq!(metadata["precise"]["rust_cfg"]["test"], true);
                        assert_eq!(answer["note"], metadata.to_string());
                    } else {
                        assert!(answer.get("metadata").is_none());
                    }
                }
            }
        }
        // Test callers still select the test impl. Namesakes on another type or path don't count.
        for (line, name, selected, complete) in [
            (17, "store", 14, false),
            (17, "check", 15, true),
            (9, "load", 6, true),
        ] {
            let params = serde_json::from_value(cursor(line, name)).expect("cursor params");
            let answer = runtime
                .block_on(server.go_to_definition(Parameters(params)))
                .expect("definition")
                .0;
            assert_eq!(answer.matches[0].line, selected);
            assert_eq!(answer.completeness.complete, complete);
            assert_eq!(answer.recovery.correction_hint.is_none(), complete);
        }
    });
}

#[test]
fn unresolved_rust_conversions_keep_the_written_path() {
    let source = "struct Failure;\n\
        impl From<u8> for Failure { fn from(_: u8) -> Self { Failure } }\n\
        impl From<u16> for Failure { fn from(_: u16) -> Self { Failure } }\n\
        fn convert() { external::read().map_err(Failure::from); }\n";
    with_indexed_files(&[("src/lib.rs", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let hit = runtime
            .block_on(
                server.search_text(Parameters(crate::mcp::types::SearchTextParams {
                    query: "from".into(),
                    word: Some(true),
                    case_sensitive: Some(true),
                    ..Default::default()
                })),
            )
            .expect("conversion")
            .0
            .matches
            .into_iter()
            .find(|hit| hit.line == 4)
            .expect("use");
        for params in [
            GoToDefinitionParams {
                target: hit.target_ref,
                ..Default::default()
            },
            GoToDefinitionParams {
                path: Some(hit.path),
                line: Some(hit.line),
                column: Some(hit.column),
                ..Default::default()
            },
        ] {
            let answer = runtime
                .block_on(server.go_to_definition(Parameters(params)))
                .expect("unknown input")
                .0;
            assert!(answer.matches.is_empty());
            assert_eq!(
                json!(answer)["next_actions"][0]["arguments"]["query"],
                "Failure::from"
            );
        }
    });
}

#[test]
fn rust_let_search_targets_distinguish_shadowed_bindings() {
    let source =
        "fn load() {\n    let output = 1;\n    let mut output = output;\n    output += 1;\n}\n";
    let files = [
        ("Cargo.toml", "[package]\nname = \"demo\"\n"),
        ("src/lib.rs", source),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        for (query, line) in [("let output", 2), ("let mut output", 3)] {
            let hit = runtime
                .block_on(
                    server.search_text(Parameters(crate::mcp::types::SearchTextParams {
                        query: query.into(),
                        ..Default::default()
                    })),
                )
                .expect("search binding")
                .0
                .matches
                .remove(0);
            assert_eq!(hit.column, column_of(source, line, "let"));
            let answers = navigation_answers(server, &json!({"target":hit.target_ref}));
            let definition = &answers[0].1["matches"][0];
            assert_eq!(definition["line"], line);
            assert_eq!(definition["column"], column_of(source, line, "output"));
            let references = &answers[2].1["matches"];
            assert!(
                references
                    .as_array()
                    .expect("binding references")
                    .iter()
                    .any(|r| r["line"] == line + 1)
            );
        }
    });
}

#[test]
fn rust_field_search_targets_follow_visibility_without_moving_the_match() {
    let source = r#"pub struct Color;
pub struct Palette { pub first: Color,
    pub secondary: Color,
    pub(crate) primary: Color, pub(in crate) muted: Color,
    /* pub decoy: Color */ pub nearby: Color,
}
fn read(p: Palette) { let _ = (p.secondary, p.primary, p.muted); }
struct Swatch { #[serde(serialize_with = "serialize_color")] value: Color }
fn serialize_color() {}
fn unknown() { let _ = external::get().primary; }
fn comment() { /* p.primary */ }
fn method() { external::get().primary(); external::get().primary (1); }
"#;
    let files = [
        ("Cargo.toml", "[package]\nname = \"demo\"\n"),
        ("src/lib.rs", source),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        for query in ["\"serialize_color\"", "serialize_color"] {
            let hits = runtime
                .block_on(
                    server.search_text(Parameters(crate::mcp::types::SearchTextParams {
                        query: query.to_owned(),
                        ..Default::default()
                    })),
                )
                .expect("search attribute")
                .0;
            let hit = hits
                .matches
                .iter()
                .find(|hit| hit.line == 8)
                .expect("attribute");
            for (tool, answer) in navigation_answers(server, &json!({"target": hit.target_ref})) {
                assert_eq!(
                    answer["target_selection"]["status"], "unresolved",
                    "{tool} {query}"
                );
                assert_eq!(answer["matches"], json!([]), "{tool} {query}");
            }
        }
        for (query, line, name) in [
            ("pub secondary", 3, Some("secondary")),
            ("pub secondary: Color", 3, Some("secondary")),
            ("secondary: Color", 3, Some("secondary")),
            ("pub(crate) primary", 4, Some("primary")),
            ("pub(in crate) muted", 4, Some("muted")),
            ("pub decoy", 5, None),
            ("pub struct Palette", 2, None),
        ] {
            let search = crate::mcp::types::SearchTextParams {
                query: query.to_owned(),
                ..Default::default()
            };
            let result = runtime
                .block_on(server.search_text(Parameters(search)))
                .expect("search")
                .0;
            let hit = &result.matches[0];
            assert_eq!(
                (hit.line, hit.column),
                (line, column_of(source, line, query))
            );
            let definitions = runtime
                .block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                    target: hit.target_ref.clone(),
                    ..Default::default()
                })))
                .expect("follow search target")
                .0
                .matches;
            let Some(name) = name else {
                // A field elsewhere on a comment or struct header line is not the target.
                assert!(
                    definitions
                        .iter()
                        .all(|d| d.kind.as_deref() != Some("field")),
                    "{query}"
                );
                continue;
            };
            assert_eq!(definitions.len(), 1, "{query}");
            let field = &definitions[0];
            assert_eq!(field.kind.as_deref(), Some("field"));
            assert_eq!(field.symbol, name, "{query}");
            assert_eq!(
                (field.line, field.column),
                (line, column_of(source, line, name))
            );
            assert_eq!(field.precision.as_deref(), Some("precise"));
            let references = runtime
                .block_on(server.find_references(Parameters(FindReferencesParams {
                    target: hit.target_ref.clone(),
                    include_definition: Some(false),
                    ..Default::default()
                })))
                .expect("follow field references")
                .0;
            if name == "primary" {
                assert_eq!(references.mode, NavigationMode::PrecisePartial);
                let action = &json!(references)["next_actions"][0];
                assert_eq!(action["tool"], "search_text");
                let search = serde_json::from_value(action["arguments"].clone()).expect("search");
                let possible = runtime
                    .block_on(server.search_text(Parameters(search)))
                    .expect("possible field reads")
                    .0;
                assert_eq!(
                    possible.matches.iter().map(|m| m.line).collect::<Vec<_>>(),
                    [7, 10, 11]
                );
                for candidate in possible.matches {
                    assert_eq!(
                        candidate.column,
                        column_of(source, candidate.line, ".primary")
                    );
                    let result = runtime
                        .block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                            target: candidate.target_ref,
                            ..Default::default()
                        })))
                        .expect("follow member candidate")
                        .0;
                    if candidate.line == 7 {
                        assert_eq!(result.matches.len(), 1);
                        assert_eq!(result.matches[0].line, field.line);
                        assert_eq!(result.matches[0].column, field.column);
                    } else {
                        assert!(result.matches.is_empty());
                    }
                }
            }
            let uses = references.matches;
            assert_eq!(uses.len(), 1, "{query}");
            assert_eq!(
                (uses[0].line, uses[0].column),
                (7, column_of(source, 7, name))
            );
            let read = serde_json::from_value(json!({
                "result_handle": result.result_handle,
                "match_id": hit.match_id,
                "presentation_mode": "json",
            }))
            .expect("read_match params");
            let proof = runtime
                .block_on(server.read_match(Parameters(read)))
                .expect("read original match")
                .structured_content
                .expect("JSON");
            assert_eq!(proof["line"], hit.line);
            assert_eq!(proof["column"], hit.column);
        }
    });
}

#[test]
fn rust_impl_definition_keeps_the_same_identity_when_followed() {
    let source = "struct A;\nimpl Trait for A { type Event = (); fn emit(&self) {} }\n";
    let files = [
        ("Cargo.toml", "[package]\nname = \"demo\"\n"),
        ("src/lib.rs", source),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        for name in ["Event", "emit"] {
            let direct = runtime
                .block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                    path: Some("src/lib.rs".to_owned()),
                    line: Some(2),
                    column: Some(column_of(source, 2, name)),
                    ..Default::default()
                })))
                .expect("definition")
                .0;
            let copied = runtime
                .block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                    target: direct.matches[0].target_ref.clone(),
                    ..Default::default()
                })))
                .expect("follow definition")
                .0;
            let id = copied
                .target_selection
                .expect("copied target")
                .selected_stable_symbol_id
                .expect("stable impl item identity");
            assert_eq!(
                direct
                    .target_selection
                    .expect("direct target")
                    .selected_stable_symbol_id
                    .as_ref(),
                Some(&id)
            );
            assert_eq!(direct.matches[0].stable_symbol_id.as_ref(), Some(&id));
        }
    });
}

#[test]
fn lua_cache_fields_are_not_references_to_a_same_named_local() {
    let path = "cache.lua";
    let source = "local function get(cache, make)
    if cache.result then return cache.result end
    local result = make()
    cache.result = result
    return result
end";
    with_indexed_files(&[(path, source)], |server| {
        let answers = navigation_answers(server, &json!({"path":path,"line":3,"column":11}));
        let refs = answers[2].1["matches"].as_array().expect("references");
        let uses: Vec<_> = refs
            .iter()
            .filter(|row| row["match_kind"] != "definition")
            .map(|row| (&row["line"], &row["column"]))
            .collect();
        assert_eq!(json!(uses), json!([[4, 20], [5, 12]]));
    });
}

#[test]
fn lua_calls_follow_the_selected_values_not_conditions_or_arguments() {
    let path = "src/pick.lua";
    let source = "local function short() end
local function long() end
local function choose(flag)
  local stored = flag and short or long
  return (flag and short or long)(short)
end
";
    with_indexed_files(&[(path, source)], |server| {
        let answers = |line, word| {
            navigation_answers(
                server,
                &json!({
                    "path": path, "line": line, "column": column_of(source, line, word),
                }),
            )
        };
        for (line, word) in [(1, "short"), (2, "long")] {
            let incoming = &answers(line, word)[4].1;
            let calls = incoming["matches"].as_array().expect("incoming calls");
            assert_eq!(calls.len(), 1);
            assert_eq!(calls[0]["call_line"], 5);
            assert_eq!(calls[0]["call_column"], column_of(source, 5, word));
        }
        let outgoing = &answers(3, "choose")[5].1;
        let calls = outgoing["matches"].as_array().expect("outgoing calls");
        let lines = calls
            .iter()
            .map(|row| row["line"].as_u64().expect("callee"));
        assert_eq!(lines.collect::<BTreeSet<_>>(), BTreeSet::from([1, 2]));
        assert_eq!(calls.len(), 2);
    });
}

#[test]
fn lua_callable_module_keeps_its_binding_and_dispatches_once() {
    let module = "local M = {}
function M.check_files(files) end
setmetatable(M, {__call = function(_, ...)
  return M.check_files(...)
end})
local mt = {}
function mt.__call() end
function M.class()
  local class = setmetatable({}, mt)
  return class
end
M.Stack = M.class()
return M
";
    let caller = "local check = require 'checker'
local function run()
  print(check)
  check.check_files({})
  check({})
  check 'file'
  check.Stack()
end
";
    let path = "src/checker/init.lua";
    let spec = "spec/checker_spec.lua";
    with_indexed_files(&[(path, module), (spec, caller)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let incoming = |file: &str, line, column| {
            runtime
                .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                    path: Some(file.into()),
                    line: Some(line),
                    column: Some(column),
                    ..Default::default()
                })))
                .expect("incoming calls")
                .0
                .matches
        };
        let call = column_of(module, 3, "__call");
        for rows in [incoming(path, 3, call), incoming(spec, 1, 7)] {
            let sites = rows.iter().map(|row| (row.call_line, row.call_column));
            assert_eq!(
                sites.collect::<Vec<_>>(),
                [(Some(5), Some(3)), (Some(6), Some(3))]
            );
        }
        let binding = runtime
            .block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                path: Some(spec.into()),
                line: Some(5),
                column: Some(3),
                ..Default::default()
            })))
            .expect("local binding")
            .0;
        assert_eq!(binding.matches.len(), 1);
        assert_eq!(
            (binding.matches[0].path.as_str(), binding.matches[0].line),
            (spec, 1)
        );
        let uses = runtime
            .block_on(server.find_references(Parameters(FindReferencesParams {
                path: Some(path.into()),
                line: Some(3),
                column: Some(call),
                include_definition: Some(false),
                ..Default::default()
            })))
            .expect("lexical references")
            .0;
        assert!(uses.matches.is_empty());
        let direct = incoming(path, 2, column_of(module, 2, "check_files"));
        let mut sources = direct
            .iter()
            .map(|row| row.source_symbol.as_str())
            .collect::<Vec<_>>();
        sources.sort_unstable();
        assert_eq!(sources, ["__call", "run"]);
        let outgoing = runtime
            .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                path: Some(spec.into()),
                line: Some(2),
                column: Some(column_of(caller, 2, "run")),
                ..Default::default()
            })))
            .expect("outgoing calls")
            .0;
        let edges = outgoing
            .matches
            .iter()
            .map(|row| (row.path.as_str(), row.line, row.call_line));
        assert_eq!(
            edges.collect::<Vec<_>>(),
            [
                (path, 2, Some(4)),
                (path, 3, Some(5)),
                (path, 3, Some(6)),
                (path, 7, Some(7)),
            ]
        );
    });
}

#[test]
fn lua_indirect_exports_do_not_prove_a_function_has_no_callers() {
    let source = "local function run() end
local function unused() end
local function lookup() end
local plugin = class(require 'base')
function plugin:init()
  self:register('start', run, unused)
  self.handlers.start()
end
local internal = { unused = unused }
return { resolve = lookup }
";
    let base =
        "local M = {}\nfunction M:register(key, f, other) self.handlers[key] = f end\nreturn M";
    let large = "-".repeat(crate::settings::DEFAULT_MAX_FILE_BYTES + 1);
    let files = [
        ("main.lua", source),
        ("base.lua", base),
        ("use.lua", "require('main').resolve()"),
        ("large.lua", large.as_str()),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        for (line, complete) in [(1, false), (2, true), (3, false)] {
            let calls = runtime
                .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                    path: Some("main.lua".into()),
                    line: Some(line),
                    column: Some(16),
                    ..Default::default()
                })))
                .expect("local function callers")
                .0;
            assert!(calls.matches.is_empty());
            assert_eq!(calls.completeness.complete, complete);
        }
    });
}

#[test]
fn lua_reexported_calls_are_candidates_when_a_global_writer_may_be_missing() {
    let ignored = "-".repeat(crate::settings::DEFAULT_MAX_FILE_BYTES + 1);
    let callable = "local M = {}\nsetmetatable(M, { __call = function() end })\nreturn M";
    let files = [
        ("large.lua", ignored.as_str()),
        ("task.lua", callable),
        ("other.lua", callable),
        (
            "tools.lua",
            "local M = {}\nM.run = require 'task'\nreturn M",
        ),
        (
            "setup.lua",
            "App = {}\nApp.tools = require 'tools'\nTools = App.tools",
        ),
        ("main.lua", "print(Tools.run)\nTools.run()\n-- Tools.run()"),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let column = Some(column_of(callable, 2, "__call"));
        for path in ["task.lua", "other.lua"] {
            let calls = runtime
                .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                    path: Some(path.into()),
                    line: Some(2),
                    column,
                    ..Default::default()
                })))
                .expect("possible calls")
                .0;
            assert!(!calls.completeness.complete);
            if path == "task.lua" {
                assert_eq!(calls.matches.len(), 1);
                let call = &calls.matches[0];
                assert_eq!(call.call_line, Some(2));
                assert_eq!(call.precision.as_deref(), Some("heuristic"));
            } else {
                assert!(calls.matches.is_empty());
            }
        }
        let refs = runtime
            .block_on(server.find_references(Parameters(FindReferencesParams {
                path: Some("task.lua".into()),
                line: Some(2),
                column,
                include_definition: Some(false),
                ..Default::default()
            })))
            .expect("written references")
            .0;
        assert!(refs.matches.is_empty());
    });
}

#[test]
fn rust_write_macros_are_calls_even_without_parentheses() {
    let source = r#"struct Out;
impl Out {
    fn write_fmt(&mut self, _: std::fmt::Arguments<'_>) {}
}
fn render(out: &mut Out, other: &mut String) {
    writeln![out];
    write! { out, "ok" };
    write!(other, "ignored");
}
"#;
    let files = [
        ("Cargo.toml", "[package]\nname = \"demo\"\n"),
        ("src/lib.rs", source),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let incoming = runtime
            .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                path: Some("src/lib.rs".into()),
                line: Some(3),
                column: Some(column_of(source, 3, "write_fmt")),
                ..Default::default()
            })))
            .expect("write_fmt callers")
            .0;
        let outgoing = runtime
            .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                path: Some("src/lib.rs".into()),
                line: Some(5),
                column: Some(column_of(source, 5, "render")),
                ..Default::default()
            })))
            .expect("render calls")
            .0;
        for calls in [&incoming.matches, &outgoing.matches] {
            let sites = calls
                .iter()
                .filter(|call| call.source_symbol == "render" && call.target_symbol == "write_fmt")
                .map(|call| (call.call_line, call.call_column))
                .collect::<Vec<_>>();
            assert_eq!(sites, [(Some(6), Some(12)), (Some(7), Some(10))]);
        }
    });
}

#[test]
fn rust_tuple_patterns_are_references_but_not_calls() {
    let source = r#"struct Flag(bool);
enum Message {
    Shortcut(Flag),
}
fn update(message: Message) -> Message {
    match message {
        Message::Shortcut(Flag(on)) => Message::Shortcut(Flag(!on)),
    }
}
"#;
    let files = [
        ("Cargo.toml", "[package]\nname = \"demo\"\n"),
        ("src/lib.rs", source),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime should start");
        let references = runtime
            .block_on(server.find_references(Parameters(FindReferencesParams {
                path: Some("src/lib.rs".to_owned()),
                line: Some(3),
                column: Some(5),
                include_definition: Some(false),
                ..Default::default()
            })))
            .expect("uses of Shortcut")
            .0;
        let uses = references.matches.iter().map(|r| (r.line, r.column));
        assert_eq!(uses.collect::<Vec<_>>(), [(7, 18), (7, 49)]);
        let incoming = runtime
            .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                path: Some("src/lib.rs".to_owned()),
                line: Some(3),
                column: Some(5),
                symbol: Some("Shortcut".to_owned()),
                ..Default::default()
            })))
            .expect("callers of Shortcut")
            .0;
        let impact = runtime
            .block_on(server.impact_bundle(Parameters(ImpactBundleParams {
                symbol: "Shortcut".to_owned(),
                ..Default::default()
            })))
            .expect("impact of Shortcut")
            .0;
        assert_eq!(incoming.mode, NavigationMode::Precise);
        assert_eq!(impact.references.len(), 2);
        for calls in [&incoming.matches, &impact.incoming_calls] {
            assert_eq!(calls.len(), 1);
            assert_eq!(
                (calls[0].call_line, calls[0].call_column),
                (Some(7), Some(49))
            );
        }
        let outgoing = runtime
            .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                path: Some("src/lib.rs".to_owned()),
                line: Some(5),
                column: Some(4),
                ..Default::default()
            })))
            .expect("calls in update")
            .0;
        let calls = outgoing
            .matches
            .iter()
            .map(|call| (call.target_symbol.as_str(), call.call_column));
        assert_eq!(
            calls.collect::<Vec<_>>(),
            [("Flag", Some(58)), ("Shortcut", Some(49))]
        );
    });
}

#[test]
fn go_build_coverage_applies_only_to_the_alternate_declaration() {
    let files = [
        ("go.mod", "module example.org/app\n"),
        ("notify_linux.go", "package app\nfunc Stop() {}\n"),
        ("notify_windows.go", "package app\nfunc Stop() {}\n"),
        ("notify.go", "package app\nfunc run() { Stop() }\n"),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime should start");
        for (path, mode, uses) in [
            ("notify_linux.go", NavigationMode::Precise, 1),
            ("notify_windows.go", NavigationMode::PrecisePartial, 0),
        ] {
            let references = runtime
                .block_on(server.find_references(Parameters(FindReferencesParams {
                    path: Some(path.to_owned()),
                    line: Some(2),
                    column: Some(6),
                    include_definition: Some(false),
                    ..Default::default()
                })))
                .expect("follow build-specific declaration")
                .0;
            assert_eq!(references.mode, mode, "{path}");
            assert_eq!(references.total_matches, uses, "{path}");
            if mode == NavigationMode::PrecisePartial {
                let callers = runtime
                    .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                        path: Some(path.to_owned()),
                        line: Some(2),
                        column: Some(6),
                        ..Default::default()
                    })))
                    .expect("callers on an alternate platform")
                    .0;
                for answer in [json!(references), json!(callers)] {
                    assert_eq!(answer["zero_hit_reason"], "query_miss");
                    let retry = answer["next_actions"]
                        .as_array()
                        .expect("follow-ups")
                        .iter()
                        .find(|action| action["tool"] == "search_text")
                        .expect("exact search");
                    assert_eq!(retry["arguments"]["query"], "Stop");
                    assert!(retry["arguments"]["path_regex"].is_null());
                }
            }
        }
    });
}

#[test]
fn go_incoming_calls_keeps_interface_callers_separate() {
    let source = concat!(
        "package app\n",
        "type service struct{}\n",
        "func (*service) Write() {}\n",
        "func (*service) Extract() {}\n",
        "func (*service) Print() {}\n",
        "func (*service) Close() {}\n",
        "func (*service) Save(int) {}\n",
        "type Parser interface { Extract() }\n",
        "func parse(p Parser) { p.Extract() }\n",
        "func direct(s *service) { s.Print() }\n",
    );
    let web = concat!(
        "package web\n",
        "type Exporter interface {\n",
        "\tWrite()\n",
        "\tPrint()\n",
        "}\n",
        "func download(e Exporter) { e.Write(); e.Print() }\n",
        "type Reset interface { Close() }\n",
        "type Shutdown interface { Close() }\n",
        "type Saver interface { Save(string) }\n",
    );
    let files = [
        ("go.mod", "module example.org/app\n"),
        ("service.go", source),
        ("web/port.go", web),
        (
            "service_test.go",
            "package app\nfunc check(s *service) { s.Write(); s.Print() }\n",
        ),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let call = |params| {
            runtime
                .block_on(server.incoming_calls(Parameters(params)))
                .expect("incoming calls")
                .0
        };
        let at = |line, name: &str| IncomingCallsParams {
            path: Some("service.go".to_owned()),
            line: Some(line),
            column: Some(column_of(source, line, name)),
            ..Default::default()
        };
        let repo = server.known_workspaces().remove(0).repository_id;
        for (line, name, path, declaration, column, site) in [
            (3, "Write", "web/port.go", 3, 2, 6),
            (
                4,
                "Extract",
                "service.go",
                8,
                column_of(source, 8, "Extract"),
                9,
            ),
        ] {
            let direct = call(at(line, name));
            let answer = json!(direct);
            let actions = answer["next_actions"].as_array().expect("follow-ups");
            if name == "Write" {
                assert_eq!(direct.completeness.total, Some(1));
                assert_eq!(direct.matches[0].path, "service_test.go");
                assert!(actions.iter().any(|a| a["tool"] == "go_to_definition"));
            } else {
                assert!(direct.matches.is_empty());
                assert_eq!(direct.completeness.total, Some(0));
                assert_eq!(answer["zero_hit_reason"], "indexed_search_complete");
                assert!(actions.iter().any(|a| a["tool"] == "search_text"));
            }
            let mut follow = actions.iter().filter(|a| a["tool"] == "incoming_calls");
            let action = follow.next().expect("separate interface query");
            assert!(follow.next().is_none());
            let args = &action["arguments"];
            assert_eq!(args["repository_id"], repo);
            assert_eq!(args["path"], path);
            assert_eq!(args["line"], declaration);
            assert_eq!(args["column"], column);
            assert!(args["symbol"].is_null() && args["target"].is_null());
            let replay = call(serde_json::from_value(args.clone()).expect("runnable arguments"));
            assert_eq!(replay.completeness.total, Some(1));
            assert_eq!(replay.matches[0].path, path);
            assert_eq!(replay.matches[0].call_line, Some(site));
        }

        // The second page has only tests, but the first contains a production caller.
        let mut print = at(5, "Print");
        print.limit = Some(1);
        let first = call(print.clone());
        assert_eq!(first.matches[0].path, "service.go");
        print.continuation = first.completeness.continuation.clone();
        let second = call(print);
        assert_eq!(second.matches[0].path, "service_test.go");
        // Two proven contracts, or only a same-named method with the wrong signature.
        for answer in [first, second, call(at(6, "Close")), call(at(7, "Save"))] {
            assert!(
                !answer
                    .recovery
                    .next_actions
                    .iter()
                    .any(|action| action.target.tool_name() == "incoming_calls")
            );
        }
    });
}

#[test]
fn go_missing_embed_limits_only_compatible_implementation_queries() {
    let source = concat!(
        "package app\n",
        "import \"context\"\n",
        "type LifecycleStream interface {\n",
        "    Context() context.Context\n",
        "    AddCleanup(func())\n",
        "}\n",
        "type Audio interface { LifecycleStream; Recv() }\n",
        "type WatchDog interface { TrackRequest(string) func() }\n",
        "type Counting interface { AddCleanup(int); Count() }\n",
        "type Flushing interface { AddCleanup(func()); Flush() }\n",
        "type Stream struct{}\n",
        "func (*Stream) Context() context.Context { return nil }\n",
        "func (*Stream) AddCleanup(func()) {}\n",
        "func (*Stream) TrackRequest(string) func() { return nil }\n",
        "func (*Stream) Flush() {}\n",
        "type Counter struct{}\n",
        "func (*Counter) AddCleanup(int) {}\n",
        "func (*Counter) Count() {}\n",
        "func attach(s LifecycleStream) { s.AddCleanup(func(){}) }\n",
    );
    let wrapper = concat!(
        "package app\n",
        "import pb \"example.org/app/proto\"\n",
        "type wrapped struct { pb.GeneratedStream; Flush int }\n",
        "func (*wrapped) AddCleanup(func()) {}\n",
    );
    let files = [
        ("go.mod", "module example.org/app\n"),
        ("stream.go", source),
        ("wrapper.go", wrapper),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        for (line, name, mode, expected) in [
            (
                3,
                "LifecycleStream",
                NavigationMode::PrecisePartial,
                &[7, 11][..],
            ),
            (5, "AddCleanup", NavigationMode::PrecisePartial, &[13]),
            (8, "TrackRequest", NavigationMode::Precise, &[14]),
            // A conflicting signature and a direct field both rule out promotion.
            (9, "AddCleanup", NavigationMode::Precise, &[17]),
            (10, "Flushing", NavigationMode::Precise, &[11]),
        ] {
            let found = runtime
                .block_on(
                    server.find_implementations(Parameters(FindImplementationsParams {
                        path: Some("stream.go".to_owned()),
                        line: Some(line),
                        column: Some(column_of(source, line, name)),
                        ..Default::default()
                    })),
                )
                .expect("implementations")
                .0;
            assert_eq!(found.mode, mode, "line {line}");
            assert_eq!(found.completeness.complete, mode == NavigationMode::Precise);
            let mut lines = found.matches.iter().map(|row| row.line).collect::<Vec<_>>();
            lines.sort_unstable();
            assert_eq!(lines, expected, "line {line}");
        }
        let references = runtime
            .block_on(server.find_references(Parameters(FindReferencesParams {
                path: Some("stream.go".to_owned()),
                line: Some(5),
                column: Some(column_of(source, 5, "AddCleanup")),
                include_definition: Some(false),
                ..Default::default()
            })))
            .expect("uses of the interface method")
            .0;
        assert_eq!(references.mode, NavigationMode::Precise);
        assert_eq!(references.total_matches, 1);
        assert_eq!(references.matches[0].line, 19);
    });
}

#[test]
fn go_jump_labels_are_distinct_from_local_variables() {
    let source = concat!(
        "package app\n",
        "func run(count int) {\n",
        "nextStart:\n",
        "\tfor offset := range count {\n",
        "\t\tif offset == 0 {\n",
        "\t\t\tcontinue nextStart\n",
        "\t\t}\n",
        "\t\tnextStart := offset\n",
        "\t\tif nextStart < 2 {\n",
        "\t\t\tcontinue nextStart\n",
        "\t\t}\n",
        "\t}\n",
        "}\n",
    );
    let files = [("go.mod", "module example.org/app\n"), ("port.go", source)];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        for (line, name, at, kind) in [
            (6, "nextStart", (3, 1), "label"),
            (10, "nextStart", (3, 1), "label"),
            (8, "offset", (4, 6), "variable"),
            (9, "nextStart", (8, 3), "variable"),
        ] {
            let cursor =
                json!({"path": "port.go", "line": line, "column": column_of(source, line, name)});
            let definition = serde_json::from_value(cursor.clone()).expect("definition params");
            let declaration = serde_json::from_value(cursor).expect("declaration params");
            let def = runtime
                .block_on(server.go_to_definition(Parameters(definition)))
                .expect("definition");
            let decl = runtime
                .block_on(server.find_declarations(Parameters(declaration)))
                .expect("declaration");
            for rows in [def.0.matches, decl.0.matches] {
                assert_eq!(rows.len(), 1, "line {line}");
                let row = &rows[0];
                assert_eq!(row.precision.as_deref(), Some("precise"));
                assert_eq!(row.symbol, name);
                assert_eq!((row.line, row.column), at);
                assert_eq!(row.kind.as_deref(), Some(kind), "line {line}");
            }
        }
    });
}

#[test]
fn go_conversions_are_references_but_not_calls() {
    let source = concat!(
        "package app\n",
        "type Key string\n",
        "type Label = string\n",
        "type Envelope struct{ Type string }\n",
        "type Value interface{}\n",
        "func decodeConfigurerJSON[K ~string](raw struct{ Type string }, newConfigurer func(K) string) Value {\n",
        "\tenv := Envelope(raw)\n",
        "\tconfigurer := newConfigurer(K(env.Type))\n",
        "\tformat := func(key Key) Label { return Label(key) }\n",
        "\treturn Value(format(Key(configurer)))\n",
        "}\n",
    );
    let files = [
        ("go.mod", "module example.org/app\n"),
        ("decode.go", source),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime should start");
        for (name, kind) in [("Key", "type"), ("Label", "type_alias")] {
            let symbols = runtime
                .block_on(server.search_symbol(Parameters(SearchSymbolParams {
                    query: name.to_owned(),
                    ..Default::default()
                })))
                .expect("search for a conversion type")
                .0;
            let hit = &symbols.matches[0];
            assert_eq!(hit.kind, kind);
            let definition = runtime
                .block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                    target: hit.target_ref.clone(),
                    ..Default::default()
                })))
                .expect("follow a conversion type")
                .0;
            assert_eq!(definition.matches[0].kind.as_deref(), Some(kind));
        }
        let definition = runtime
            .block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                path: Some("decode.go".to_owned()),
                line: Some(8),
                column: Some(30),
                ..Default::default()
            })))
            .expect("resolve the conversion type")
            .0;
        let k = &definition.matches[0];
        assert_eq!(k.kind.as_deref(), Some("type_parameter"));
        assert_eq!((k.line, k.column), (6, 27));
        let references = runtime
            .block_on(server.find_references(Parameters(FindReferencesParams {
                target: k.target_ref.clone(),
                include_definition: Some(false),
                ..Default::default()
            })))
            .expect("find uses of K")
            .0;
        assert!(
            references
                .matches
                .iter()
                .any(|r| (r.line, r.column) == (8, 30))
        );
        for params in [
            IncomingCallsParams {
                path: Some("decode.go".to_owned()),
                line: Some(6),
                column: Some(27),
                symbol: Some("K".to_owned()),
                ..Default::default()
            },
            IncomingCallsParams {
                target: k.target_ref.clone(),
                ..Default::default()
            },
        ] {
            let incoming = runtime
                .block_on(server.incoming_calls(Parameters(params)))
                .expect("inspect callers of K")
                .0;
            assert_eq!(incoming.mode, NavigationMode::Precise);
            assert!(incoming.completeness.complete);
            assert!(incoming.matches.is_empty());
        }
        let outgoing = runtime
            .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                path: Some("decode.go".to_owned()),
                line: Some(6),
                column: Some(6),
                ..Default::default()
            })))
            .expect("inspect calls in decodeConfigurerJSON")
            .0;
        let calls = outgoing.matches.iter().map(|call| {
            (
                call.target_symbol.as_str(),
                call.call_line,
                call.call_column,
            )
        });
        assert_eq!(
            calls.collect::<Vec<_>>(),
            [
                ("newConfigurer", Some(8), Some(16)),
                ("format", Some(10), Some(15))
            ]
        );
    });
}

#[test]
fn go_instantiated_functions_are_calls_only_when_invoked() {
    let source = concat!(
        "package app\n",
        "type TCPGroup struct{}\n",
        "type Registry[T any] []T\n",
        "func newGroupRegistry[T any](items ...T) Registry[T] { return items }\n",
        "func run(handlers []func(), i int) {\n",
        "\t_, _ = newGroupRegistry[*TCPGroup], newGroupRegistry[*TCPGroup]()\n",
        "\t_ = newGroupRegistry[Registry[*TCPGroup]](nil)\n",
        "\t_ = newGroupRegistry[\n",
        "\t\t[]*TCPGroup,\n",
        "\t]()\n",
        "\t_ = newGroupRegistry[*TCPGroup]\n",
        "\t(newGroupRegistry[*TCPGroup])()\n",
        "\t_ = Registry[*TCPGroup](nil)\n",
        "\thandlers[i]()\n",
        "}\n",
    );
    let files = [("go.mod", "module example.org/app\n"), ("group.go", source)];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let references = runtime
            .block_on(server.find_references(Parameters(FindReferencesParams {
                path: Some("group.go".to_owned()),
                line: Some(4),
                column: Some(6),
                include_definition: Some(false),
                ..Default::default()
            })))
            .expect("uses of newGroupRegistry")
            .0;
        assert_eq!(references.total_matches, 6);
        let incoming = runtime
            .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                path: Some("group.go".to_owned()),
                line: Some(4),
                column: Some(6),
                ..Default::default()
            })))
            .expect("callers of newGroupRegistry")
            .0;
        let outgoing = runtime
            .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                path: Some("group.go".to_owned()),
                line: Some(5),
                column: Some(6),
                ..Default::default()
            })))
            .expect("calls in run")
            .0;
        assert_eq!(incoming.mode, NavigationMode::Precise);
        assert!(incoming.completeness.complete);
        assert_eq!(outgoing.mode, NavigationMode::Precise);
        for calls in [incoming.matches, outgoing.matches] {
            let sites = calls.iter().map(|call| {
                (
                    call.target_symbol.as_str(),
                    call.call_line,
                    call.call_column,
                )
            });
            assert_eq!(
                sites.collect::<Vec<_>>(),
                [
                    ("newGroupRegistry", Some(6), Some(38)),
                    ("newGroupRegistry", Some(7), Some(6)),
                    ("newGroupRegistry", Some(8), Some(6)),
                    ("newGroupRegistry", Some(12), Some(3)),
                ]
            );
        }
    });
}

#[test]
fn recursion_is_a_call_in_both_directions_but_passing_a_function_is_not() {
    let source =
        "function visit(n: number): void {\n  const callback = visit;\n  if (n) visit(n - 1);\n}\n";
    with_indexed_files(&[("tree.ts", source)], |server| {
        let target = json!({"path":"tree.ts", "line":1, "column":10});
        for (tool, answer) in navigation_answers(server, &target) {
            if matches!(tool, "incoming_calls" | "outgoing_calls") {
                assert_eq!(answer["completeness"]["total"], 1, "{tool}");
                assert_eq!(answer["matches"][0]["call_line"], 3, "{tool}");
            }
        }
    });
}

#[test]
fn reference_pages_keep_production_uses_ahead_of_colocated_tests() {
    let files = [
        ("src/widget.ts", "export function draw() {}"),
        (
            "src/widget.test.ts",
            "import { draw } from './widget';\ndraw();",
        ),
        ("src/window.ts", "import { draw } from './widget';\ndraw();"),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let mut params = FindReferencesParams {
            path: Some("src/widget.ts".into()),
            line: Some(1),
            column: Some(17),
            include_definition: Some(false),
            limit: Some(2),
            ..Default::default()
        };
        for path in ["src/window.ts", "src/widget.test.ts"] {
            let page = runtime
                .block_on(server.find_references(Parameters(params.clone())))
                .expect("reference page")
                .0;
            assert_eq!(page.completeness.total, Some(4));
            let sites = page
                .matches
                .iter()
                .map(|m| (m.path.as_str(), m.line))
                .collect::<Vec<_>>();
            assert_eq!(sites, [(path, 1), (path, 2)]);
            params.continuation = page.completeness.continuation;
        }
        assert!(params.continuation.is_none());
        let mut callers = IncomingCallsParams {
            path: params.path,
            line: params.line,
            column: params.column,
            limit: Some(1),
            ..Default::default()
        };
        for path in ["src/window.ts", "src/widget.test.ts"] {
            let page = runtime
                .block_on(server.incoming_calls(Parameters(callers.clone())))
                .expect("caller page")
                .0;
            assert_eq!(page.completeness.total, Some(2));
            assert_eq!(page.matches.len(), 1);
            assert_eq!(page.matches[0].call_path.as_deref(), Some(path));
            callers.continuation = page.completeness.continuation;
        }
        assert!(callers.continuation.is_none());
    });
}

#[test]
fn typescript_module_outlines_own_calls_in_both_directions() {
    use crate::mcp::types::DocumentSymbolsParams;

    let source = concat!(
        "export let resolveSync: () => void = () => { processResolve(); };\n",
        "function processResolve() {}\n",
    );
    for path in ["loader.mts", "index.cts"] {
        with_indexed_files(&[(path, source)], |server| {
            let runtime = tokio::runtime::Runtime::new().expect("runtime");
            let outline = runtime
                .block_on(server.document_symbols(Parameters(DocumentSymbolsParams {
                    path: path.into(),
                    ..Default::default()
                })))
                .expect("TypeScript module outline")
                .0;
            assert_eq!(outline.symbols[0].symbol, "resolveSync");
            assert_eq!(outline.symbols[1].symbol, "processResolve");
            let hits = runtime
                .block_on(server.search_symbol(Parameters(SearchSymbolParams {
                    query: "resolveSync".into(),
                    ..Default::default()
                })))
                .expect("arrow binding")
                .0;
            assert_eq!(hits.matches.len(), 1);
            let calls = runtime
                .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                    target: hits.matches[0].target_ref.clone(),
                    ..Default::default()
                })))
                .expect("calls in the arrow")
                .0;
            assert_eq!(calls.matches.len(), 1);
            assert_eq!(calls.matches[0].target_symbol, "processResolve");
            let callers = runtime
                .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                    target: outline.symbols[1].target_ref.clone(),
                    ..Default::default()
                })))
                .expect("callers of the helper")
                .0;
            assert_eq!(callers.matches.len(), 1);
            assert_eq!(callers.matches[0].source_symbol, "resolveSync");
        });
    }
}

#[test]
fn typescript_symbol_method_owns_calls_but_not_object_callbacks() {
    let path = "instrumentation.ts";
    let source = "export class Instrumentation implements Disposable {
  constructor(private shouldReport = true) { this.report() }
  track() {
    return {
      [Symbol.dispose]: () => this.report(),
      [Symbol.asyncDispose]: () => this.report(),
    }
  }
  report() {}
  [Symbol.dispose]() {
    this.shouldReport && this.report()
  }
}
class Dynamic {
  [Symbol.for('dispose')]() {}
  [Symbol.dispose.description]() {}
}";
    with_indexed_files(&[(path, source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let callers = runtime
            .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                path: Some(path.into()),
                line: Some(9),
                column: Some(3),
                ..Default::default()
            })))
            .expect("report callers")
            .0;
        let owners = callers.matches.iter().map(|m| {
            let callback = m.enclosing_anonymous_callback.map(|site| site.line);
            (m.source_symbol.as_str(), m.line, m.call_line, callback)
        });
        assert_eq!(
            owners.collect::<Vec<_>>(),
            [
                ("constructor", 2, Some(2), None),
                ("track", 3, Some(5), Some(5)),
                ("track", 3, Some(6), Some(6)),
                ("[Symbol.dispose]", 10, Some(11), None),
            ]
        );

        let at = |line, column| OutgoingCallsParams {
            path: Some(path.into()),
            line: Some(line),
            column: Some(column),
            ..Default::default()
        };
        let outgoing = |params| {
            runtime
                .block_on(server.outgoing_calls(Parameters(params)))
                .expect("outgoing calls")
                .0
                .matches
        };
        assert!(outgoing(at(1, 14)).is_empty());
        let mut targets = vec![at(10, 3)];
        for query in ["dispose", "[Symbol.dispose]"] {
            let hits = runtime
                .block_on(server.search_symbol(Parameters(SearchSymbolParams {
                    query: query.into(),
                    ..Default::default()
                })))
                .expect("method outline")
                .0;
            assert_eq!(hits.matches.len(), 1);
            let hit = &hits.matches[0];
            assert_eq!(hit.symbol, "[Symbol.dispose]");
            assert_eq!(
                (hit.kind.as_str(), hit.line, hit.column),
                ("method", 10, Some(3))
            );
            assert_eq!(
                hit.stable_symbol_id,
                callers.matches[3].source_stable_symbol_id
            );
            targets.push(OutgoingCallsParams {
                target: hit.target_ref.clone(),
                ..Default::default()
            });
        }
        for target in targets {
            let calls = outgoing(target);
            assert_eq!(calls.len(), 1);
            let call = &calls[0];
            assert_eq!(
                (call.target_symbol.as_str(), call.line, call.column),
                ("report", 9, 3)
            );
            assert_eq!((call.call_line, call.call_column), (Some(11), Some(31)));
        }
    });
}

#[test]
fn typescript_named_arrows_own_their_nested_calls() {
    let source = concat!(
        "function stop() {}\n",
        "function run() {\n",
        "  const restart = async () => {\n",
        "    stop();\n",
        "  };\n",
        "  restart();\n",
        "  stop();\n",
        "  return { restart, action: () => {\n",
        "    stop();\n",
        "  } };\n",
        "}\n",
        "function wrap() {\n",
        "  return function named() { stop(); };\n",
        "}\n",
    );
    with_indexed_files(&[("app.ts", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let callers = runtime
            .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                symbol: Some("stop".to_owned()),
                ..Default::default()
            })))
            .expect("callers")
            .0;
        let sites = callers
            .matches
            .iter()
            .map(|m| (m.call_line, m.source_symbol.as_str()))
            .collect::<BTreeMap<_, _>>();
        assert_eq!(
            sites,
            BTreeMap::from([
                (Some(4), "restart"),
                (Some(7), "run"),
                (Some(9), "action"),
                (Some(13), "named")
            ])
        );
        let outer = runtime
            .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                symbol: Some("wrap".into()),
                ..Default::default()
            })))
            .expect("the wrapper returns the function without calling it")
            .0;
        assert!(outer.matches.is_empty());
        let actions = runtime
            .block_on(server.search_symbol(Parameters(SearchSymbolParams {
                query: "action".into(),
                ..Default::default()
            })))
            .expect("object action")
            .0;
        assert_eq!(actions.matches.len(), 1);
        let calls = runtime
            .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                target: actions.matches[0].target_ref.clone(),
                ..Default::default()
            })))
            .expect("calls in the object action")
            .0;
        assert_eq!(calls.matches.len(), 1);
        assert_eq!(calls.matches[0].call_line, Some(9));
        assert!(calls.matches[0].enclosing_anonymous_callback.is_none());
        let inner = runtime
            .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                path: Some("app.ts".to_owned()),
                line: Some(3),
                column: Some(9),
                ..Default::default()
            })))
            .expect("calls in arrow")
            .0;
        assert_eq!(inner.matches.len(), 1);
        assert_eq!(inner.matches[0].call_line, Some(4));
        let definition = runtime
            .block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                path: Some("app.ts".to_owned()),
                line: Some(6),
                column: Some(3),
                ..Default::default()
            })))
            .expect("arrow definition")
            .0;
        let followed = runtime
            .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                target: definition.matches[0].target_ref.clone(),
                ..Default::default()
            })))
            .expect("follow arrow definition")
            .0;
        assert_eq!(followed.matches.len(), 1);
        assert_eq!(followed.matches[0].call_line, Some(4));
    });
}

#[test]
fn typescript_deferred_functions_own_calls_but_memoized_values_do_not() {
    let source = concat!(
        "import React, { useCallback, useMemo } from 'react';\n",
        "function useTextBuffer() {\n",
        "  const newline = useCallback((): void => {}, []);\n",
        "  const handleInput = useCallback(\n",
        "    (key: string) => {\n",
        "      if (key === 'return') newline();\n",
        "      else newline();\n",
        "    }, [newline]);\n",
        "  const enter = React.useCallback(function () { newline(); }, [newline]);\n",
        "  const result = useMemo(() => newline(), [newline]);\n",
        "  const buffer = { submit: enter };\n",
        "  buffer.submit = () => {\n",
        "    newline();\n",
        "  };\n",
        "  return { handleInput, enter, result };\n",
        "}\n",
        "function bind(value: { flush(): void; reset(): void }) {}\n",
        "bind({\n",
        "  async flush() { newlineAtEnd(); },\n",
        "  reset() { newlineAtEnd(); }\n",
        "});\n",
        "function newlineAtEnd() {}\n",
    );
    with_indexed_files(&[("buffer.ts", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let callers = runtime
            .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                path: Some("buffer.ts".to_owned()),
                line: Some(3),
                column: Some(9),
                ..Default::default()
            })))
            .expect("callers of newline")
            .0;
        let sites = callers
            .matches
            .iter()
            .map(|m| (m.call_line, (m.source_symbol.as_str(), m.line)))
            .collect::<BTreeMap<_, _>>();
        assert_eq!(
            sites,
            BTreeMap::from([
                (Some(6), ("handleInput", 4)),
                (Some(7), ("handleInput", 4)),
                (Some(9), ("enter", 9)),
                (Some(10), ("useTextBuffer", 2)),
                (Some(13), ("submit", 12)),
            ])
        );
        let assigned = callers
            .matches
            .iter()
            .find(|caller| caller.source_symbol == "submit")
            .expect("assigned callback");
        let calls = runtime
            .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                target: assigned.target_ref.clone(),
                ..Default::default()
            })))
            .expect("follow the callback, not the original method")
            .0;
        assert_eq!(calls.matches.len(), 1);
        assert_eq!(calls.matches[0].target_symbol, "newline");
        assert_eq!(calls.matches[0].call_line, Some(13));
        let callers = runtime
            .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                symbol: Some("newlineAtEnd".into()),
                ..Default::default()
            })))
            .expect("callers inside contextual methods")
            .0;
        assert_eq!(callers.matches.len(), 2);
        for caller in callers.matches {
            let calls = runtime
                .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                    target: caller.target_ref,
                    ..Default::default()
                })))
                .expect("follow the method body")
                .0;
            assert_eq!(calls.matches.len(), 1, "{}", caller.source_symbol);
            assert_eq!(calls.matches[0].call_line, caller.call_line);
        }
    });
}

#[test]
fn shared_reference_choices_preserve_kotlin_imports_and_goose_dispatch() {
    let files = [
        (
            "Props.kt",
            "package props\nval String.code get() = length\nval Int.code get() = this\n",
        ),
        (
            "Functions.kt",
            "package props\nfun pick(x: String) = x\nfun pick(x: Int) = x\n",
        ),
        (
            "App.kt",
            "package app\nimport props.code\nimport props.pick\nfun read(x: String) = x.code\n",
        ),
        (
            "main.goose",
            "enum Shape { Circle, Dot }\nfn area(x: Shape.Circle) -> i64 { 1 }\nfn area(x: Shape.Dot) -> i64 { 0 }\nfn show(x: Shape) -> i64 { area(x) }\n",
        ),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        for (path, line, name, file) in [
            ("App.kt", 2, "code", "Props.kt"),
            ("App.kt", 3, "pick", "Functions.kt"),
            ("main.goose", 4, "area", "main.goose"),
        ] {
            let hits = runtime
                .block_on(
                    server.search_text(Parameters(crate::mcp::types::SearchTextParams {
                        query: name.into(),
                        ..Default::default()
                    })),
                )
                .expect("shared name")
                .0;
            let hit = hits
                .matches
                .iter()
                .find(|m| m.path == path && m.line == line)
                .expect("reference");
            for question in [
                json!({"target":hit.target_ref}),
                json!({"path":path,"line":line,"column":hit.column,"symbol":name}),
            ] {
                for (tool, answer) in navigation_answers(server, &question) {
                    let selection = &answer["target_selection"];
                    assert_eq!(
                        selection["status"], "disambiguation_required",
                        "{tool} {path}: {selection}"
                    );
                    let choices = selection["candidates"].as_array().expect("choices");
                    assert_eq!(choices.len(), 2);
                    let locations = choices
                        .iter()
                        .map(|c| (c["path"].as_str(), c["line"].as_u64()))
                        .collect::<BTreeSet<_>>();
                    assert_eq!(
                        locations,
                        BTreeSet::from([(Some(file), Some(2)), (Some(file), Some(3))])
                    );
                }
            }
        }
    });
}

#[test]
fn tsx_search_tag_targets_resolve_to_the_component() {
    let source = "function Row() { return null }\nfunction Menu() { return <Row /> }\n";
    with_indexed_files(&[("menu.tsx", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let hit = runtime
            .block_on(
                server.search_text(Parameters(crate::mcp::types::SearchTextParams {
                    query: "<Row".into(),
                    ..Default::default()
                })),
            )
            .expect("opening tag")
            .0
            .matches
            .remove(0);
        assert_eq!(hit.column, column_of(source, 2, "<Row"));
        let answer = runtime
            .block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                target: hit.target_ref,
                ..Default::default()
            })))
            .expect("follow component")
            .0;
        assert_eq!(answer.matches[0].symbol, "Row");
        assert_eq!(answer.matches[0].line, 1);
    });
}

#[test]
fn python_unknown_receivers_offer_same_file_fields_only_as_candidates() {
    let source = "class PageLinks:
    def __init__(self):
        self.ids = set()
        self.references = []
        self.name = ''
        self.slug = ''
def check_links(pages):
    for target, page in pages.items():
        for reference in page.references:
            if reference not in pages[target].ids:
                print(page.name, page.slug, page.owner, 'page.ids')
";
    let other = "class Other:
    def __init__(self):
        self.slug = ''
        self.owner = ''
";
    let path = "pages.py";
    with_indexed_files(&[(path, source), ("other.py", other)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let hits = runtime
            .block_on(
                server.search_text(Parameters(crate::mcp::types::SearchTextParams {
                    query: "references|ids|name|slug|owner".into(),
                    pattern_type: Some(crate::mcp::types::SearchPatternType::Regex),
                    ..Default::default()
                })),
            )
            .expect("search for attributes")
            .0;
        for (name, line, declaration) in [
            ("references", 9, Some(4)),
            ("ids", 10, Some(3)),
            ("name", 11, None),  // common built-in attribute
            ("slug", 11, None),  // two classes declare it
            ("owner", 11, None), // declared only in another file
            ("ids", 11, None),   // string literal
        ] {
            let column = column_of(source, line, name);
            let hit = hits
                .matches
                .iter()
                .find(|hit| hit.path == path && hit.line == line && hit.column == column)
                .expect("attribute hit");
            if let Some(at) = declaration {
                let refs = runtime
                    .block_on(server.find_references(Parameters(FindReferencesParams {
                        path: Some(path.into()),
                        line: Some(at),
                        column: Some(column_of(source, at, name)),
                        ..Default::default()
                    })))
                    .expect("reverse lookup")
                    .0;
                assert!(refs.matches.iter().any(|row| row.path == path
                    && row.line == line
                    && row.column == column
                    && row.precision.as_deref() == Some("heuristic")));
            }
            for params in [
                GoToDefinitionParams {
                    path: Some(path.into()),
                    line: Some(line),
                    column: Some(column),
                    ..Default::default()
                },
                GoToDefinitionParams {
                    target: hit.target_ref.clone(),
                    ..Default::default()
                },
            ] {
                let answer = runtime
                    .block_on(server.go_to_definition(Parameters(params)))
                    .expect("definition lookup")
                    .0;
                assert!(answer.matches.is_empty() && !answer.completeness.complete);
                let selection = answer.target_selection.expect("selection");
                assert_eq!(selection.symbol_query, name);
                assert!(selection.selected_stable_symbol_id.is_none());
                let Some(at) = declaration else {
                    assert!(selection.candidates.is_empty(), "{name} at {line}");
                    continue;
                };
                assert_eq!(answer.mode, NavigationMode::UnavailableNoPrecise);
                assert_eq!(
                    answer.recovery.error_code.as_deref(),
                    Some("DISAMBIGUATION_REQUIRED")
                );
                assert_eq!(selection.candidates.len(), 1);
                let field = &selection.candidates[0];
                assert_eq!(field.container.as_deref(), Some("PageLinks"));
                assert_eq!(field.symbol, name);
                assert_eq!(field.kind, "field");
                assert_eq!(field.path, path);
                assert_eq!((field.line, field.column), (at, Some(14)));
            }
        }
    });
}

#[test]
fn python_literals_do_not_borrow_references_from_interpolations() {
    let source = "passed = 3\ndef report(values):\n    print(f'{passed} passed {values[0]:{passed}.1f}')  # passed\n";
    with_indexed_files(&[("summary.py", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let hits = runtime
            .block_on(
                server.search_text(Parameters(crate::mcp::types::SearchTextParams {
                    query: "passed|1f|0".into(),
                    pattern_type: Some(crate::mcp::types::SearchPatternType::Regex),
                    ..Default::default()
                })),
            )
            .expect("search")
            .0;
        assert_eq!(hits.matches.len(), 7);
        for hit in hits.matches.iter().filter(|hit| hit.line == 3) {
            let text = &source.lines().nth(2).expect("format line")[hit.column - 1..];
            for question in [
                json!({"target": hit.target_ref}),
                json!({"path":hit.path, "line":hit.line, "column":hit.column}),
            ] {
                let answers = navigation_answers(server, &question);
                if text.starts_with("passed}") {
                    assert_eq!(answers[0].1["matches"][0]["line"], 1);
                    continue;
                }
                for (tool, answer) in answers {
                    assert_eq!(
                        answer["target_selection"]["status"], "unresolved",
                        "{tool} {question}"
                    );
                    let expected = text
                        .split(|c: char| !c.is_ascii_alphanumeric())
                        .next()
                        .expect("token");
                    assert_eq!(answer["target_selection"]["symbol_query"], expected);
                    assert_eq!(answer["matches"], json!([]), "{tool} {question}");
                }
            }
        }
    });
}

#[test]
fn typescript_literals_and_switch_labels_do_not_select_a_namesake_or_the_enclosing_method() {
    let source = concat!(
        "const user = 1;\n",
        "function emit(name: string) {}\n",
        "function save() { emit('user-saved'); }\n",
        "function handle(op: string) { switch (op) { case 'in': save(); break; default: break; } }\n",
        "function walk() { outer: while (true) { continue outer; } }\n",
        "enum Action { Continue, Break }\n",
    );
    with_indexed_files(&[("app.ts", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        for (line, query) in [
            (3, "user-saved"),
            (4, "case 'in'"),
            (4, "default:"),
            (4, "break;"),
            (5, "continue outer"),
        ] {
            let hits = runtime
                .block_on(
                    server.search_text(Parameters(crate::mcp::types::SearchTextParams {
                        query: query.into(),
                        ..Default::default()
                    })),
                )
                .expect("search")
                .0;
            for question in [
                json!({"target": hits.matches[0].target_ref}),
                json!({"path":"app.ts", "line":line, "column":column_of(source,line,query)}),
            ] {
                for (tool, answer) in navigation_answers(server, &question) {
                    assert_eq!(
                        answer["target_selection"]["status"], "unresolved",
                        "{tool}: {query}"
                    );
                    assert_eq!(answer["matches"], json!([]), "{tool}: {query}");
                }
            }
        }
    });
}

#[test]
fn typescript_union_keys_offer_only_compatible_property_declarations() {
    let source = concat!(
        "interface Grep { matches: string[]; payload?: string }\n",
        "interface List { files: string[]; payload?: string }\n",
        "interface Read { files: string[]; payload?: string; include?: string[] }\n",
        "const result: Grep | List | Read = { files: [], payload: 'ok' };\n",
    );
    with_indexed_files(&[("app.ts", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let hits = runtime
            .block_on(
                server.search_text(Parameters(crate::mcp::types::SearchTextParams {
                    query: "payload:".to_owned(),
                    ..Default::default()
                })),
            )
            .expect("search contextual key")
            .0;
        for question in [
            json!({"target": hits.matches[0].target_ref}),
            json!({"path":"app.ts", "line":4, "column":column_of(source,4,"payload")}),
        ] {
            for (tool, answer) in navigation_answers(server, &question) {
                let selection = &answer["target_selection"];
                assert_eq!(
                    selection["status"], "disambiguation_required",
                    "{tool} {question}"
                );
                assert_eq!(selection["candidate_count"], 2, "{tool}");
                assert!(selection["selected_stable_symbol_id"].is_null());
                let mut lines = selection["candidates"]
                    .as_array()
                    .expect("choices")
                    .iter()
                    .map(|c| c["line"].as_u64())
                    .collect::<Vec<_>>();
                lines.sort_unstable();
                assert_eq!(lines, [Some(2), Some(3)], "{tool}");
            }
        }
    });
}

#[test]
fn typescript_returned_shorthand_calls_reach_the_arrow_without_merging_properties() {
    let hook = "export const useCopy = () => {
  const load = () => {};
  const reset = () => {};
  return { load, reset, busy: false };
};
export const other = () => {
  const load = () => {};
  return { load };
};";
    let editor = "import { useCopy, other } from './hook';
export function Editor() {
  const copy = useCopy();
  const read = copy.load;
  if (copy.busy) return;
  [1].forEach(() => {
    copy.reset();
    copy.load();
    copy.reset();
  });
  const { reset: clear } = useCopy();
  [2].forEach(() => clear());
}
function changed(flag: boolean) {
  const written = useCopy();
  written.load = () => {};
  written.load();
  const escaped = useCopy();
  const alias = escaped;
  alias.load = () => {};
  escaped.load();
  const ambiguous = flag ? useCopy() : other();
  ambiguous.load();
  let rebound = useCopy();
  rebound = { ...rebound, load: () => {} };
  rebound.load();
  const distinct = other();
  distinct.load();
}";
    with_indexed_files(&[("hook.ts", hook), ("editor.tsx", editor)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        for (line, name, sites) in [(2, "load", &[8][..]), (3, "reset", &[7, 9, 12][..])] {
            let column = column_of(hook, line, name);
            let calls = runtime
                .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                    path: Some("hook.ts".into()),
                    line: Some(line),
                    column: Some(column),
                    ..Default::default()
                })))
                .expect("arrow callers")
                .0;
            assert_eq!(
                calls
                    .matches
                    .iter()
                    .filter_map(|row| row.call_line)
                    .collect::<Vec<_>>(),
                sites
            );
            assert!(
                calls.matches.iter().all(|row| row.source_symbol == "Editor"
                    && row.enclosing_anonymous_callback.is_some())
            );
            let refs = runtime
                .block_on(server.find_references(Parameters(FindReferencesParams {
                    path: Some("hook.ts".into()),
                    line: Some(line),
                    column: Some(column),
                    include_definition: Some(false),
                    ..Default::default()
                })))
                .expect("arrow references")
                .0;
            assert_eq!(refs.matches.len(), sites.len() + 1);
            assert!(
                refs.matches
                    .iter()
                    .any(|row| row.path == "hook.ts" && row.line == 4)
            );
        }
        let definition = runtime
            .block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                path: Some("editor.tsx".into()),
                line: Some(8),
                column: Some(column_of(editor, 8, "load")),
                ..Default::default()
            })))
            .expect("written property")
            .0;
        assert_eq!(definition.matches.len(), 1);
        assert_eq!(definition.matches[0].line, 4);
        let local = runtime
            .block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                path: Some("editor.tsx".into()),
                line: Some(12),
                column: Some(column_of(editor, 12, "clear")),
                ..Default::default()
            })))
            .expect("follow destructured binding")
            .0;
        assert_eq!(local.matches.len(), 1);
        assert_eq!(local.matches[0].line, 11);
        let outgoing = runtime
            .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                symbol: Some("Editor".into()),
                ..Default::default()
            })))
            .expect("editor calls")
            .0;
        let cleared: Vec<_> = outgoing
            .matches
            .iter()
            .filter(|row| row.call_line == Some(12))
            .map(|row| (row.path.as_str(), row.line))
            .collect();
        assert_eq!(cleared, [("hook.ts", 3)]);
        let load = outgoing
            .matches
            .iter()
            .filter(|row| row.call_line == Some(8))
            .collect::<Vec<_>>();
        assert_eq!(load.len(), 1);
        assert_eq!(load[0].line, 2);
        let followed = runtime
            .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                target: load[0].target_ref.clone(),
                ..Default::default()
            })))
            .expect("follow the arrow rather than the property")
            .0;
        assert_eq!(followed.matches.len(), 1);
        assert_eq!(followed.matches[0].call_line, Some(8));
    });
}

#[test]
fn typescript_unused_function_outline_does_not_borrow_namesake_references() {
    let source = "function make() {
  function build() {}
}
function build() {}
build();";
    with_indexed_files(&[("main.ts", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let symbols = runtime
            .block_on(server.search_symbol(Parameters(SearchSymbolParams {
                query: "build".into(),
                ..Default::default()
            })))
            .expect("both functions")
            .0;
        for (line, expected) in [(2, &[][..]), (4, &[5])] {
            let target = symbols
                .matches
                .iter()
                .find(|row| row.line == line)
                .expect("function outline");
            let refs = runtime
                .block_on(server.find_references(Parameters(FindReferencesParams {
                    target: target.target_ref.clone(),
                    include_definition: Some(false),
                    ..Default::default()
                })))
                .expect("references to this outline only")
                .0;
            assert_eq!(refs.mode, NavigationMode::Precise);
            assert_eq!(
                refs.matches.iter().map(|row| row.line).collect::<Vec<_>>(),
                expected
            );
        }
    });
}

#[test]
fn typescript_factory_callers_separate_known_and_escaped_receivers() {
    let factory = "export function make() {
  function save() {}
  return { save };
}";
    let calls = "import { make } from './factory';
declare function share(o: unknown): void;
export function run(other: any) {
  const own = make();
  own.save();
  const shared = make();
  share(shared);
  shared.save();
  other.save();
}";
    with_indexed_files(&[("factory.ts", factory), ("main.ts", calls)], |server| {
        let answer = tokio::runtime::Runtime::new()
            .expect("runtime")
            .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                path: Some("factory.ts".into()),
                line: Some(2),
                column: Some(column_of(factory, 2, "save")),
                ..Default::default()
            })))
            .expect("named callback callers")
            .0;
        assert!(!answer.completeness.complete);
        let sites = answer
            .matches
            .iter()
            .map(|row| (row.call_line, row.precision.as_deref()))
            .collect::<Vec<_>>();
        assert_eq!(
            sites,
            [(Some(5), Some("precise")), (Some(8), Some("heuristic"))]
        );
    });
}

#[test]
fn typescript_callback_property_calls_belong_only_to_the_selected_body() {
    let contract = "export function run(opts: { finish: () => void }) { opts.finish() }";
    let client = "import { run } from './api'\nfunction flush() {}\nrun({ finish() { flush() } })\nrun({ async finish() { flush() } })\nrun({ finish: () => flush() })\nrun({ finish: function () { flush() } })";
    with_indexed_files(&[("api.ts", contract), ("use.ts", client)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let hits = runtime
            .block_on(
                server.search_text(Parameters(crate::mcp::types::SearchTextParams {
                    query: "finish".into(),
                    ..Default::default()
                })),
            )
            .expect("callback occurrences")
            .0;
        assert_eq!(hits.matches.len(), 6);
        for hit in hits.matches {
            for target in [None, hit.target_ref] {
                let calls = runtime
                    .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                        path: target.is_none().then(|| hit.path.clone()),
                        line: target.is_none().then_some(hit.line),
                        column: target.is_none().then_some(hit.column),
                        target,
                        ..Default::default()
                    })))
                    .expect("outgoing calls")
                    .0;
                let names: Vec<_> = calls
                    .matches
                    .iter()
                    .map(|m| m.target_symbol.as_str())
                    .collect();
                let expected = (hit.path == "use.ts").then_some("flush");
                assert_eq!(names, expected.as_slice(), "{}:{}", hit.path, hit.line);
                if let Some(call) = calls.matches.first() {
                    assert_eq!(call.call_line, Some(hit.line));
                }
            }
        }
        let outline = runtime
            .block_on(server.search_symbol(Parameters(SearchSymbolParams {
                query: "finish".into(),
                ..Default::default()
            })))
            .expect("callback outlines")
            .0
            .matches
            .into_iter()
            .find(|hit| hit.path == "use.ts" && hit.line == 4)
            .expect("async method");
        let calls = runtime
            .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                path: Some(outline.path),
                line: Some(outline.line),
                column: outline.column,
                ..Default::default()
            })))
            .expect("calls from the outline start")
            .0;
        assert_eq!(calls.mode, NavigationMode::Precise);
        assert_eq!(calls.matches.len(), 1);
        assert_eq!(calls.matches[0].call_line, Some(4));
        assert_eq!(calls.matches[0].target_symbol, "flush");
    });
}

#[test]
fn typescript_contextual_accessor_calls_belong_to_the_selected_body() {
    use crate::mcp::types::SearchTextParams;

    let source = "interface Box { value: number }
function read() { return 1 }
function write(n: number) {}
export function make(): Box {
  return { get value() { return read() }, set value(n: number) { write(n) } }
}";
    let usage = "import { make } from './box'\nmake().value;";
    with_indexed_files(&[("box.ts", source), ("use.ts", usage)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let symbols = runtime
            .block_on(server.search_symbol(Parameters(SearchSymbolParams {
                query: "value".into(),
                ..Default::default()
            })))
            .expect("property and accessor outlines")
            .0;
        for (query, outline, expected) in [
            ("value:", Some("value:"), None),
            ("value()", Some("get value"), Some("read")),
            ("value(n", Some("set value"), Some("write")),
            ("value;", None, None),
        ] {
            let hits = runtime
                .block_on(server.search_text(Parameters(SearchTextParams {
                    query: query.into(),
                    ..Default::default()
                })))
                .expect("search for the property")
                .0;
            let hit = &hits.matches[0];
            let text = hit.target_ref.clone().expect("coordinate target");
            let mut targets = vec![None, Some(text)];
            if let Some(start) = outline {
                let column = column_of(source, hit.line, start);
                let symbol = symbols
                    .matches
                    .iter()
                    .find(|row| row.line == hit.line && row.column == Some(column))
                    .expect("selected outline");
                targets.push(Some(symbol.target_ref.clone().expect("outline target")));
                if let Some(callee) = expected {
                    let incoming = runtime
                        .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                            symbol: Some(callee.into()),
                            ..Default::default()
                        })))
                        .expect("accessor caller")
                        .0;
                    assert_eq!(incoming.matches.len(), 1);
                    assert_eq!(
                        incoming.matches[0].source_stable_symbol_id,
                        symbol.stable_symbol_id
                    );
                }
            }
            for target in targets {
                let path = target.is_none().then(|| hit.path.clone());
                let line = target.is_none().then_some(hit.line);
                let column = target.is_none().then_some(hit.column);
                let references = runtime
                    .block_on(server.find_references(Parameters(FindReferencesParams {
                        path: path.clone(),
                        line,
                        column,
                        target: target.clone(),
                        include_definition: Some(false),
                        ..Default::default()
                    })))
                    .expect("contract references")
                    .0;
                assert_eq!(references.mode, NavigationMode::Precise);
                assert!(references.completeness.complete);
                let sites = references
                    .matches
                    .iter()
                    .map(|row| (row.path.as_str(), row.line, row.column));
                assert_eq!(
                    sites.collect::<Vec<_>>(),
                    [
                        ("box.ts", 5, column_of(source, 5, "value()")),
                        ("box.ts", 5, column_of(source, 5, "value(n")),
                        ("use.ts", 2, column_of(usage, 2, "value")),
                    ],
                    "{query}: {target:?}"
                );
                let calls = runtime
                    .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                        path,
                        line,
                        column,
                        target,
                        ..Default::default()
                    })))
                    .expect("accessor calls")
                    .0;
                let callees = calls.matches.iter().map(|call| call.target_symbol.as_str());
                assert!(callees.eq(expected), "{query}: {:?}", calls.matches);
            }
        }
    });
}

#[test]
fn typescript_method_and_destructured_binding_keep_distinct_callers() {
    let source = concat!(
        "interface Registry { mount(): void; }\n",
        "function build(): Registry {\n",
        "  return {\n",
        "    mount() {}\n",
        "  };\n",
        "}\n",
        "function run() {\n",
        "  const { mount } = build();\n",
        "  mount();\n",
        "}\n",
        "function direct(reg: Registry) { reg.mount(); }\n",
    );
    with_indexed_files(&[("app.ts", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime should start");
        let binding = runtime
            .block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                path: Some("app.ts".to_owned()),
                line: Some(9),
                column: Some(3),
                ..Default::default()
            })))
            .expect("locate destructured method")
            .0;
        assert_eq!(binding.matches[0].line, 8);
        let methods = runtime
            .block_on(server.search_symbol(Parameters(SearchSymbolParams {
                query: "mount".to_owned(),
                ..Default::default()
            })))
            .expect("search for method")
            .0;
        let implementation = methods
            .matches
            .iter()
            .find(|hit| hit.line == 4)
            .expect("method");
        let at_binding = runtime
            .block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                path: Some("app.ts".to_owned()),
                line: Some(8),
                column: Some(11),
                ..Default::default()
            })))
            .expect("select the local declaration")
            .0;
        assert_eq!(at_binding.matches[0].line, 8);
        for (target, line) in [
            (at_binding.matches[0].target_ref.clone(), 9),
            (binding.matches[0].target_ref.clone(), 9),
            (implementation.target_ref.clone(), 11),
        ] {
            let calls = runtime
                .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                    target,
                    ..Default::default()
                })))
                .expect("follow result target")
                .0;
            assert_eq!(calls.mode, NavigationMode::Precise);
            assert_eq!(calls.matches.len(), 1);
            assert_eq!(calls.matches[0].call_line, Some(line));
        }
    });
}

#[test]
fn overload_signatures_and_body_share_only_their_own_callers() {
    let source = "export class Client {\n  async send(x: string): Promise<void>;\n  async send(x: number): Promise<void>;\n  async send(x: string | number) { write(x); }\n  run() { this.send(3); }\n}\nfunction write(x: string | number) {}\n";
    let unrelated = "class Other { send() {} run() { this.send(); } }\n";
    with_indexed_files(
        &[("client.ts", source), ("other.ts", unrelated)],
        |server| {
            let runtime = tokio::runtime::Runtime::new().expect("runtime should start");
            let search = SearchSymbolParams {
                query: "send".to_owned(),
                path_regex: Some("^client[.]ts$".to_owned()),
                ..Default::default()
            };
            let hits = runtime
                .block_on(server.search_symbol(Parameters(search)))
                .expect("search overloads")
                .0
                .matches;
            assert_eq!(hits.len(), 3);
            let definitions = runtime
                .block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                    target: hits[0].target_ref.clone(),
                    ..Default::default()
                })))
                .expect("follow signature")
                .0;
            assert_eq!(definitions.matches.len(), 3);
            for definition in definitions.matches {
                let hit = hits
                    .iter()
                    .find(|hit| hit.line == definition.line)
                    .expect("declaration");
                assert_eq!(definition.stable_symbol_id, hit.stable_symbol_id);
                let calls = runtime
                    .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                        target: definition.target_ref,
                        ..Default::default()
                    })))
                    .expect("follow method overload")
                    .0;
                assert_eq!(calls.matches.len(), 1);
                assert_eq!(calls.matches[0].target_symbol, "write");
                assert_eq!(calls.matches[0].call_line, Some(4));
            }
            for hit in hits {
                let params = FindReferencesParams {
                    target: hit.target_ref,
                    include_definition: Some(false),
                    ..Default::default()
                };
                let references = runtime
                    .block_on(server.find_references(Parameters(params)))
                    .expect("follow overload")
                    .0
                    .matches;
                assert_eq!(references.len(), 1, "declaration on line {}", hit.line);
                assert_eq!(
                    (references[0].path.as_str(), references[0].line),
                    ("client.ts", 5)
                );
            }
        },
    );
}

#[test]
fn typescript_overload_targets_find_the_calls_in_the_implementation() {
    let source = "function parse(value: string) { return Number(value); }
export function read(value: string): number;
export function read(value: string) { return parse(value); }
read('1');
";
    with_indexed_files(&[("client.ts", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let definitions = runtime
            .block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                path: Some("client.ts".into()),
                line: Some(4),
                column: Some(1),
                ..Default::default()
            })))
            .expect("read definitions")
            .0;
        assert_eq!(definitions.matches.len(), 2);
        for definition in definitions.matches {
            let calls = runtime
                .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                    target: definition.target_ref,
                    ..Default::default()
                })))
                .expect("calls in read")
                .0;
            assert_eq!(calls.matches.len(), 1);
            assert_eq!(calls.matches[0].target_symbol, "parse");
            assert_eq!(calls.matches[0].call_line, Some(3));
        }
    });
}

#[test]
fn roc_annotated_local_calls_follow_the_body_in_its_own_scope() {
    let source = "step = |n| n
run = |n| {
    step : U64 -> U64
    step = |x| if x == 0 { x } else { step(x - 1) }
    step(n)
}
other = step(1)
";
    with_indexed_files(&[("main.roc", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let hit = runtime
            .block_on(server.search_symbol(Parameters(SearchSymbolParams {
                query: "step".into(),
                ..Default::default()
            })))
            .expect("search")
            .0
            .matches
            .into_iter()
            .find(|hit| hit.line == 3)
            .expect("annotated local");
        let definition = runtime
            .block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                path: Some("main.roc".into()),
                line: Some(5),
                column: Some(5),
                ..Default::default()
            })))
            .expect("local definition")
            .0;
        assert_eq!(definition.matches[0].line, 4);
        for target in [hit.target_ref, definition.matches[0].target_ref.clone()] {
            let incoming = runtime
                .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                    target: target.clone(),
                    ..Default::default()
                })))
                .expect("local callers")
                .0;
            let mut lines = incoming
                .matches
                .iter()
                .map(|m| m.call_line)
                .collect::<Vec<_>>();
            lines.sort_unstable();
            assert_eq!(lines, [Some(4), Some(5)]);
            let outgoing = runtime
                .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                    target,
                    ..Default::default()
                })))
                .expect("recursive call")
                .0;
            assert_eq!(outgoing.matches.len(), 1);
            assert_eq!(outgoing.matches[0].call_line, Some(4));
        }
    });
}

#[test]
fn roc_nested_inspection_keeps_both_hooks_selectable() {
    let source = r#"Cmd := [].{
    Err := [TimedOut].{ to_inspect : Err -> Str }
    Output := [Success].{ to_inspect : Output -> Str }
}
show : Try(Cmd.Output, [Failed(Cmd.Err)]) -> Str
show = |result| Str.inspect(result)
"#;
    with_indexed_files(&[("Cmd.roc", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let answer = runtime
            .block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                path: Some("Cmd.roc".into()),
                line: Some(6),
                column: Some(column_of(source, 6, ")")),
                ..Default::default()
            })))
            .expect("inspection dependencies")
            .0;
        let selection = serde_json::to_value(answer.target_selection).expect("choices");
        assert_eq!(
            selection["status"], "disambiguation_required",
            "{selection}"
        );
        assert_eq!(selection["candidate_count"], 2);
        assert_eq!(selection["candidates"][0]["line"], 2);
        assert_eq!(selection["candidates"][1]["line"], 3);
    });
}

#[test]
fn roc_operators_do_not_navigate_to_an_operand_without_a_hook() {
    let source = "right = 1\nexpect 2 == right\nexpect 2 != right\nexpect 2 < right\nexpect 2 > right\nexpect 2 <= right\nexpect 2 >= right\na = 2 + right\nb = 2 - right\n";
    with_indexed_files(&[("main.roc", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        for operator in ["==", "!=", "<", ">", "<=", ">=", "+", "-"] {
            let hit = runtime
                .block_on(
                    server.search_text(Parameters(crate::mcp::types::SearchTextParams {
                        query: operator.to_owned(),
                        ..Default::default()
                    })),
                )
                .expect("comparison")
                .0
                .matches
                .remove(0);
            for params in [
                GoToDefinitionParams {
                    target: hit.target_ref,
                    ..Default::default()
                },
                GoToDefinitionParams {
                    path: Some(hit.path),
                    line: Some(hit.line),
                    column: Some(hit.column + operator.len() - 1),
                    ..Default::default()
                },
            ] {
                let answer = runtime
                    .block_on(server.go_to_definition(Parameters(params)))
                    .expect("operator")
                    .0;
                assert!(answer.matches.is_empty());
                assert!(!answer.completeness.complete);
                assert_eq!(
                    answer.target_selection.expect("selection").symbol_query,
                    operator
                );
            }
        }
    });
}

#[test]
fn roc_opaque_union_types_and_patterns_are_references_but_not_constructors() {
    let source = "module [repack]\nPacket a := [Data a, Empty]\n\
                  repack : Packet (List U8) -> Packet (Items(U8))\n\
                  repack = |@Packet(x)| @Packet(x)\n\
                  Items a : List a\n";
    with_indexed_files(&[("Packet.roc", source)], |server| {
        let packet = navigation_answers(
            server,
            &json!({"path":"Packet.roc", "line":2, "column":1, "include_definition":false}),
        );
        let refs = packet[2].1["matches"].as_array().expect("wrapper uses");
        assert_eq!(refs.len(), 4);
        let repack =
            navigation_answers(server, &json!({"path":"Packet.roc", "line":4, "column":1}));
        for answer in [&packet[4].1, &repack[5].1] {
            let calls = answer["matches"].as_array().expect("wrapper calls");
            assert_eq!(calls.len(), 1);
            assert_eq!(calls[0]["call_line"], 4);
            assert_eq!(calls[0]["call_column"], 24);
        }
        let items = navigation_answers(
            server,
            &json!({"path":"Packet.roc", "line":5, "column":1, "include_definition":false}),
        );
        assert_eq!(items[2].1["matches"][0]["line"], 3);
        assert_eq!(items[4].1["matches"], json!([]));
    });
}

#[test]
fn an_untyped_roc_pattern_offers_declarations_without_choosing_a_union() {
    let source = "ConnectErr : [TimedOut, Refused]\nStreamErr : [TimedOut, Busy]\n\
                  show = |err| match err {\n    TimedOut => 0\n    Busy => 1\n}\n";
    with_indexed_files(&[("Main.roc", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        for (line, expected) in [(4, &[1, 2][..]), (5, &[2][..])] {
            let question = json!({"path":"Main.roc", "line":line, "column":5});
            for (tool, answer) in navigation_answers(server, &question) {
                if !matches!(tool, "go_to_definition" | "find_declarations") {
                    continue;
                }
                assert_eq!(answer["matches"], json!([]));
                assert_eq!(answer["error_code"], "UNRESOLVED_NAME");
                let action = &answer["next_actions"][0];
                assert_eq!(action["tool"], "search_symbol");
                let params = serde_json::from_value(action["arguments"].clone()).expect("lookup");
                let results = runtime
                    .block_on(server.search_symbol(Parameters(params)))
                    .expect("symbols")
                    .0;
                let mut lines = results.matches.iter().map(|m| m.line).collect::<Vec<_>>();
                lines.sort_unstable();
                assert_eq!(lines, expected, "{tool} at {line}");
            }
        }
    });
}

#[test]
fn roc_import_paths_are_files_even_when_the_basename_is_a_symbol() {
    let source = "import \"page.html\" as html : List(U8)\npage = 1\nbody = html\n";
    with_indexed_files(
        &[
            ("web/Main.roc", source),
            ("web/page.html", "hello"),
            ("page.html", "other"),
        ],
        |server| {
            let runtime = tokio::runtime::Runtime::new().expect("runtime");
            let hit = runtime
                .block_on(
                    server.search_text(Parameters(crate::mcp::types::SearchTextParams {
                        query: "page.html".into(),
                        ..Default::default()
                    })),
                )
                .expect("import")
                .0
                .matches
                .remove(0);
            for question in [
                json!({"path":"web/Main.roc", "line":1, "column":8}),
                json!({"target":hit.target_ref}),
            ] {
                for (tool, answer) in navigation_answers(server, &question) {
                    if matches!(tool, "go_to_definition" | "find_references") {
                        assert_eq!(answer["matches"], json!([]), "{tool}");
                        assert_eq!(answer["target_selection"]["symbol_query"], "page.html");
                    }
                    if tool == "go_to_definition" {
                        let action = &answer["next_actions"][0];
                        assert_eq!(action["tool"], "list_files");
                        let params = serde_json::from_value(action["arguments"].clone())
                            .expect("file lookup");
                        let files = runtime
                            .block_on(server.list_files(Parameters(params)))
                            .expect("asset")
                            .0
                            .files;
                        assert_eq!(files.len(), 1);
                        assert_eq!(files[0].path, "web/page.html");
                    }
                }
            }
        },
    );
}

#[test]
fn roc_dropped_arguments_keep_their_spelling_for_navigation() {
    let source = r#"app "preview" packages { cli: "example" } imports [Task, Stdout] provides [main] to cli
main =
    Task.attempt (read left) \result ->
        when result is
            Ok beforeLines ->
                Task.attempt (read right) \next ->
                    when next is
                        Ok afterLines ->
                            {} <- Stdout.line (Str.joinWith (render { color: Bool.true } beforeLines afterLines) "\n") |> await
                            Task.ok {}
                        Err msg -> Task.err msg
            Err msg -> Task.err msg
"#;
    with_indexed_files(&[("main.roc", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let hit = runtime
            .block_on(
                server.search_text(Parameters(crate::mcp::types::SearchTextParams {
                    query: "beforeLines".into(),
                    ..Default::default()
                })),
            )
            .expect("text hits")
            .0
            .matches
            .into_iter()
            .find(|row| row.line == 9)
            .expect("argument");
        for question in [
            json!({"path":"main.roc", "line":9, "column":hit.column}),
            json!({"target":hit.target_ref}),
        ] {
            for (tool, answer) in navigation_answers(server, &question) {
                if matches!(tool, "go_to_definition" | "find_references") {
                    assert_eq!(answer["target_selection"]["symbol_query"], "beforeLines");
                    assert_eq!(answer["target_selection"]["status"], "unresolved");
                    assert_eq!(answer["completeness"]["complete"], false);
                }
            }
        }
    });
}

#[test]
fn roc_bare_pipeline_stages_are_calls_but_passed_functions_are_not() {
    let source = "module [run]
step = |x| x
run = |x| [x |> step, step]
expect
    result = [1] |> List.map(step) |> step
    result == [1]
expect
    { value } = { value: 1 } |> step
    value == 1
";
    with_indexed_files(&[("Steps.roc", source)], |server| {
        let at = |line| {
            navigation_answers(
                server,
                &json!({"path":"Steps.roc", "line":line, "column":1}),
            )
        };
        let step = at(2);
        let incoming = step[4].1["matches"].as_array().expect("call sites");
        assert_eq!(incoming.len(), 3);
        for (line, column) in [(3, 17), (5, 39), (8, 33)] {
            assert!(
                incoming
                    .iter()
                    .any(|hit| hit["call_line"] == line && hit["call_column"] == column),
                "{incoming:?}"
            );
        }
        assert!(
            incoming
                .iter()
                .any(|hit| hit["call_line"] == 8 && hit["source_symbol"] == "Steps.roc")
        );
        let run = at(3);
        let outgoing = run[5].1["matches"].as_array().expect("called stages");
        assert_eq!(outgoing.len(), 1);
        assert_eq!(outgoing[0]["call_column"], 17);
    });
}

#[test]
fn roc_error_propagation_keeps_callback_and_guarded_calls_in_the_function() {
    let source = "module [visit]
check = |x| Ok(x)
apply = |x, f| f(x)
done = |x| Ok(x)
visit = |item|
    check(item)?
    child = item |> apply(|x|
        check(x)?

        Ok(x))
        |> done
    when child is
        Ok(next) if !(next == item) -> visit(next)
        _ -> done(item)
other = |x| done(x)
";
    with_indexed_files(&[("Walk.roc", source)], |server| {
        let visit = navigation_answers(server, &json!({"path":"Walk.roc","line":5,"column":1}));
        let calls = visit[5].1["matches"].as_array().expect("outgoing calls");
        let mut lines: Vec<_> = calls
            .iter()
            .map(|c| c["call_line"].as_u64().expect("call site line"))
            .collect();
        lines.sort_unstable();
        assert_eq!(lines, [6, 7, 8, 11, 13, 14]);
    });
}

#[test]
fn roc_parenthesized_field_is_called_only_in_callee_position() {
    let source = "module [run, pass]\nApi : { apply : U64 -> U64 }\n\
                  run : Api -> U64\nrun = |api| (api.apply)(1)\n\
                  pass : Api -> U64\npass = |api| identity(api.apply)(2)\n";
    with_indexed_files(&[("Api.roc", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let incoming = runtime
            .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                path: Some("Api.roc".to_owned()),
                line: Some(2),
                column: Some(column_of(source, 2, "apply")),
                ..Default::default()
            })))
            .expect("callers of the record field")
            .0;
        assert_eq!(incoming.matches.len(), 1);
        assert_eq!(incoming.matches[0].call_line, Some(4));
    });
}

#[test]
fn roc_tuple_impact_coordinates_select_the_binding_inside_the_pattern() {
    let source = r#"interface Steps exposes [take] imports []
take = \state ->
    when symbol state 'x' is
        Ok start ->
            (value, rest) = parse start \byte -> byte != 'x'

            symbol rest 'x'
            |> Result.map \end ->
                ((state, value), end)

        Err _ ->
            (value, rest) = parse state \byte -> byte != ' '

            Ok ((state, value), rest)

render = \items ->
    items |> List.map \item ->
        (_, source) = split item.source
        (_, target) = split item.target
        (source, target)
"#;
    with_indexed_files(&[("Steps.roc", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let hits = runtime
            .block_on(
                server.search_text(Parameters(crate::mcp::types::SearchTextParams {
                    query: "value".into(),
                    ..Default::default()
                })),
            )
            .expect("tuple bindings and uses")
            .0;
        let usage = hits
            .matches
            .iter()
            .find(|hit| hit.line == 14)
            .expect("second arm");
        let impact = runtime
            .block_on(server.impact_bundle(Parameters(ImpactBundleParams {
                target: usage.target_ref.clone(),
                ..Default::default()
            })))
            .expect("impact of the second binding")
            .0;
        let binding = &impact.symbols[0];
        assert_eq!(
            (binding.line, binding.column),
            (12, Some(column_of(source, 12, "value")))
        );
        let references = runtime
            .block_on(server.find_references(Parameters(FindReferencesParams {
                path: Some(binding.path.clone()),
                line: Some(binding.line),
                column: binding.column,
                include_definition: Some(false),
                ..Default::default()
            })))
            .expect("follow the displayed location")
            .0;
        assert_eq!(references.matches.len(), 1);
        assert_eq!(references.matches[0].line, usage.line);

        let symbols = runtime
            .block_on(server.search_symbol(Parameters(SearchSymbolParams {
                query: "target".into(),
                ..Default::default()
            })))
            .expect("binding after a discard")
            .0;
        let hit = symbols.matches.first().expect("second tuple binding");
        let expected = (19, Some(column_of(source, 19, "target")));
        assert_eq!((hit.line, hit.column), expected);
        let impact = runtime
            .block_on(server.impact_bundle(Parameters(ImpactBundleParams {
                target: hit.target_ref.clone(),
                ..Default::default()
            })))
            .expect("impact of the selected symbol")
            .0;
        let binding = &impact.symbols[0];
        assert_eq!((binding.line, binding.column), expected);
    });
}

#[test]
fn roc_recovered_outline_stays_partial_through_its_last_page() {
    use crate::mcp::types::{DocumentSymbolsParams, ResultIncompleteReason};

    let mut source = String::from("interface Parser exposes [read0] imports []\n");
    for n in 0..5 {
        source.push_str(&format!(
            "read{n} =\n    (buf, _) <- take byte (stop \"}}\")\n        |> map\n    buf\n"
        ));
    }
    source.push_str("byte : Parser U8\nbyte = \\input -> input\n");
    with_indexed_files(&[("Parser.roc", &source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let page = |continuation| {
            runtime
                .block_on(server.document_symbols(Parameters(DocumentSymbolsParams {
                    path: "Parser.roc".into(),
                    limit: Some(4),
                    continuation,
                    ..Default::default()
                })))
                .expect("recovered outline")
                .0
        };
        let first = page(None);
        assert!(first.truncated);
        let last = page(Some(
            first.completeness.continuation.clone().expect("next page"),
        ));
        assert!(!last.truncated);
        for page in [&first, &last] {
            assert!(!page.completeness.complete);
            assert_eq!(page.completeness.total, None);
            assert_eq!(
                page.completeness.incomplete_reasons,
                [ResultIncompleteReason::DiagnosticCoverage]
            );
        }
        let names: Vec<_> = first
            .symbols
            .iter()
            .chain(&last.symbols)
            .map(|s| s.symbol.as_str())
            .collect();
        assert_eq!(names, ["read0", "read1", "read2", "read3", "read4", "byte"]);
        // `take byte (stop ...)` passes `byte` as a value, not a callee.
        let calls = runtime
            .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                path: Some("Parser.roc".into()),
                line: Some(23),
                column: Some(1),
                ..Default::default()
            })))
            .expect("incoming calls to byte")
            .0;
        assert!(calls.matches.is_empty());
    });
}

#[test]
fn roc_outline_recovers_a_signature_and_lambda_inside_a_file_error() {
    use crate::mcp::types::DocumentSymbolsParams;

    let source = r#"interface Emit exposes [render] imports []
render = \words ->
    text = words |> format |> format
    format text
merge = \parts, item ->
    when inspect parts item is
        ([.. as prefix, Word a], Word b) ->
            joined = Str.concat a b |> Word
            prefix |> List.append joined
        _ -> List.append parts item

format : Str -> Str
format = \input ->
    Str.trim input
"#;
    with_indexed_files(&[("Emit.roc", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let outline = runtime
            .block_on(server.document_symbols(Parameters(DocumentSymbolsParams {
                path: "Emit.roc".into(),
                ..Default::default()
            })))
            .expect("outline")
            .0;
        assert!(!outline.completeness.complete);
        assert_eq!(outline.completeness.total, None);
        let rows = outline.symbols.iter().map(|s| (s.symbol.as_str(), s.line));
        assert_eq!(
            rows.collect::<Vec<_>>(),
            [("render", 2), ("merge", 5), ("format", 13)]
        );
        let incoming = runtime
            .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                path: Some("Emit.roc".into()),
                line: Some(13),
                column: Some(1),
                ..Default::default()
            })))
            .expect("format callers")
            .0;
        let mut sites = incoming
            .matches
            .iter()
            .map(|row| (row.line, row.call_line))
            .collect::<Vec<_>>();
        sites.sort_unstable();
        assert_eq!(sites, [(2, Some(3)), (2, Some(3)), (2, Some(4))]);
    });
}

#[test]
fn roc_legacy_tuple_call_stays_with_the_decoder_before_the_next_declaration() {
    use crate::mcp::types::DocumentSymbolsParams;

    let source = r#"interface Wire exposes [decode] imports []
make = \(a, b) -> a
decode = Reader.run
    \bytes, @Wire {} ->
        when bytes is
            [a, b, ..] -> { result: Ok (make (a, b)), rest: List.dropFirst bytes 2 }
            _ -> { result: Err Short, rest: bytes }

other = \(a, b) -> b
"#;
    let path = "Wire.roc";
    with_indexed_files(&[(path, source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let outline = runtime
            .block_on(server.document_symbols(Parameters(DocumentSymbolsParams {
                path: path.into(),
                ..Default::default()
            })))
            .expect("outline")
            .0;
        assert!(!outline.symbols.iter().any(|row| row.symbol == "result"));
        for (name, kind, start, end) in [("decode", "const", 3, 7), ("other", "function", 9, 9)] {
            let row = outline
                .symbols
                .iter()
                .find(|row| row.symbol == name)
                .expect("decoder declaration");
            assert_eq!(row.kind, kind);
            assert_eq!((row.line, row.column, row.end_line), (start, 1, Some(end)));
        }
        let callers = runtime
            .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                path: Some(path.into()),
                line: Some(2),
                column: Some(1),
                ..Default::default()
            })))
            .expect("callers")
            .0;
        assert_eq!(callers.matches.len(), 1);
        let call = &callers.matches[0];
        assert_eq!((call.source_symbol.as_str(), call.line), ("decode", 3));
        assert_eq!((call.call_line, call.call_column), (Some(6), Some(41)));
        let outgoing = runtime
            .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                path: Some(path.into()),
                line: Some(3),
                column: Some(1),
                ..Default::default()
            })))
            .expect("decoder calls")
            .0;
        assert_eq!(outgoing.matches[0].target_symbol, "make");
        assert!(!outgoing.completeness.complete);
    });
}

#[test]
fn roc_wildcard_arm_preserves_the_next_outline_and_both_files_references() {
    use crate::mcp::types::{DocumentSymbolsParams, SearchSymbolPathClass};

    let source = r#"app "route" packages { pf: "https://example.org/pf" } imports [Pages] provides [main] to pf
main = \req ->
    when path req is
        ["rows"] -> select rows
        ["404"] -> missing
        [""] -> Pages.index { rows, } |> send
        _ -> missing

rows = [
    42,
]
missing = Task.ok { status: 404 }
send = \body -> Task.ok body
"#;
    let files = [("app/server.roc", source), ("docs/app/server.roc", source)];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let search = runtime
            .block_on(server.search_symbol(Parameters(SearchSymbolParams {
                query: "rows".into(),
                path_class: Some(SearchSymbolPathClass::Any),
                ..Default::default()
            })))
            .expect("indexed values")
            .0;
        assert_eq!(search.matches.len(), 2);
        for (path, _) in files {
            let outline = runtime
                .block_on(server.document_symbols(Parameters(DocumentSymbolsParams {
                    path: path.into(),
                    ..Default::default()
                })))
                .expect("live outline")
                .0;
            assert!(!outline.completeness.complete);
            let rows = outline
                .symbols
                .iter()
                .find(|s| s.symbol == "rows")
                .expect("rows");
            assert_eq!(
                (rows.kind.as_str(), rows.line, rows.column, rows.end_line),
                ("const", 9, 1, Some(11))
            );
            let indexed = search
                .matches
                .iter()
                .find(|s| s.path == path)
                .expect("same file");
            assert!(rows.stable_symbol_id.is_some());
            assert_eq!(indexed.stable_symbol_id, rows.stable_symbol_id);
            for (line, target, expected) in [
                (Some(9), None, [(4, 28), (6, 31)]),
                (None, indexed.target_ref.clone(), [(4, 28), (6, 31)]),
                (Some(12), None, [(5, 20), (7, 14)]),
            ] {
                let refs = runtime
                    .block_on(server.find_references(Parameters(FindReferencesParams {
                        target,
                        path: line.map(|_| path.into()),
                        line,
                        column: line.map(|_| 1),
                        include_definition: Some(false),
                        ..Default::default()
                    })))
                    .expect("same-file references")
                    .0;
                assert_eq!(refs.mode, NavigationMode::Precise);
                let sites = refs
                    .matches
                    .iter()
                    .map(|row| (row.path.as_str(), row.line, row.column));
                assert_eq!(
                    sites.collect::<Vec<_>>(),
                    expected.map(|(l, c)| (path, l, c))
                );
            }
        }
    });
}

#[test]
fn roc_legacy_record_update_keeps_lost_lambda_names_and_outlines_in_their_file() {
    use crate::mcp::types::DocumentSymbolsParams;

    // Recovery swallows `choose` into a field annotation and `generate` into
    // the infix expression in `src`. Neither name has an identifier node.
    let source = r#"app "sim" packages { pf: "https://example.org/sim" } imports [Queue, PrioQueue] provides [dispatch] to pf
dispatch = \w, id ->
    when id is
        Start p -> generate w p
        Next p -> choose w p
reset = \w, p ->
    x = 0
    { w &
        time: x,
        patient: p,
    }
choose = \{ xs, seed }, id ->
    n = List.len xs
    if n < 2 then
        Err Empty
    else
        partner =
            when Queue.getAt xs id is
                Ok patient -> patient
                Err OutOfBounds -> crash "bad"
        src = Queue.find xs (\x -> x.id == id)
        when src is
            Err NotFound -> Err Empty
            Ok x -> Ok x
check = \x ->
    when x is
        _ -> x
generate = \w, id ->
    { time, events } = w
    later = events |> PrioQueue.enqueue id
    { w & events: later }
example = """
ghost = \a, b -> a
"""
# fiction = \a -> a
finish = \x -> x
"#;
    let copy = source.replace("\nchoose =", "\n\nchoose =");
    let queue = "interface Queue exposes [getAt, find] imports []\ngetAt = \\q, id -> q\nfind = \\q, f -> q\n";
    let files = [
        ("sim/main.roc", source),
        ("docs/sim/main.roc", copy.as_str()),
        ("sim/Queue.roc", queue),
        ("docs/sim/Queue.roc", queue),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        for (offset, (path, text)) in files.into_iter().take(2).enumerate() {
            let outline = runtime
                .block_on(server.document_symbols(Parameters(DocumentSymbolsParams {
                    path: path.into(),
                    ..Default::default()
                })))
                .expect("legacy outline")
                .0;
            let functions: Vec<_> = outline
                .symbols
                .iter()
                .filter(|item| item.kind == "function")
                .map(|item| (item.symbol.as_str(), item.line, item.end_line))
                .collect();
            assert_eq!(
                functions,
                [
                    ("dispatch", 2, Some(5)),
                    ("reset", 6, Some(11)),
                    ("choose", 12 + offset, Some(24 + offset)),
                    ("check", 25 + offset, Some(27 + offset)),
                    ("generate", 28 + offset, Some(31 + offset)),
                    ("finish", 36 + offset, Some(36 + offset)),
                ]
            );
            for (name, site, line) in [("generate", 4, 28), ("choose", 5, 12)] {
                let definition = runtime
                    .block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                        path: Some(path.into()),
                        line: Some(site),
                        column: Some(column_of(text, site, name)),
                        ..Default::default()
                    })))
                    .expect("recovered definition")
                    .0;
                assert_eq!(definition.mode, NavigationMode::Precise);
                assert_eq!(definition.matches.len(), 1);
                let hit = &definition.matches[0];
                assert_eq!(
                    (hit.path.as_str(), hit.line, hit.column),
                    (path, line + offset, 1)
                );
            }
            for (line, site) in [(2, 18), (3, 21)] {
                let incoming = runtime
                    .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                        path: Some(path.replace("main.roc", "Queue.roc")),
                        line: Some(line),
                        column: Some(1),
                        ..Default::default()
                    })))
                    .expect("legacy qualified call")
                    .0;
                assert_eq!(incoming.matches.len(), 1, "{path} {site}");
                let caller = &incoming.matches[0];
                assert_eq!(
                    (caller.path.as_str(), caller.line, caller.call_line),
                    (path, 12 + offset, Some(site + offset))
                );
            }
        }
    });
}

#[test]
fn roc_legacy_applications_belong_to_the_indented_caller_not_the_file() {
    let pages = r#"interface Pages exposes [blogPost, home, callback, detail, render] imports []
blogPost = \model -> model
home = \model -> model
callback = \model -> model
detail = \model -> model
render = \opts, x, y -> x
"#;
    let grouped = r#"app "demo" packages { pf: "https://example.org/package" }
    imports [Pages.{ render }]
    provides [show] to pf
show =
    when result is
        Ok right ->
            {} <- Out.line (Str.joinWith (render { color: Bool.true } left right) "\n") |> await
            Task.ok {}
        Err _ -> Task.err 1
"#;
    let app = r#"app "server"
    packages { pf: "https://example.org/web.tar.br" }
    imports [Pages]
    provides [main] to pf

main = \req ->
    when req is
        Ok post ->
            Pages.blogPost {
                post: Pages.detail { post, }, callback: Pages.callback,
            }
            |> success
        Err _ -> Pages.home { posts, }
        _ -> Pages.home

other = Pages.blogPost
hold = pass Pages.callback { post, }
success = \body -> body
"#;
    // Recovery flattens the functions after the multiline record update into its block.
    let nested = r#"app "sim" packages { pf: "https://example.org/sim" } imports [Queue, PrioQueue] provides [attempt] to pf
attempt = \w, p ->
    if w.ready > 0 then
        Ok (serve w p)
    else
        Err Full
serve = \w, p ->
    { time, events } = w
    { w &
        time: time,
        events: events,
    }
hold = \p ->
    held = pass Queue.enqueue p
    held
arrive = \w, p ->
    { events, waiting } = w
    when attempt w p is
        Ok done -> done
        Err Full ->
            next = Queue.enqueue waiting p
            later = events |> PrioQueue.enqueue p
            { w & events: later, waiting: next }
"#;
    let pipeline = r#"interface Parser exposes [parse] imports []
parse = \input ->
    { data: Str.toUtf8 input, line: 1 }
    |> skip
    |> parseNode # keep both stages
    |> Result.map \(node, _) -> [node]
skip : State -> State
skip = \state -> state
parseNode = \state -> Ok (state, state)
shadow = \skip -> { data: Str.toUtf8 x } |> skip
"#;
    let modern = "module [active, check]\nactive = True\ncheck = || if active { 1 } else { 2 }\n";
    let files = [
        ("server.roc", app),
        ("Pages.roc", pages),
        ("report.roc", grouped),
        ("sim.roc", nested),
        ("Parser.roc", pipeline),
        (
            "Queue.roc",
            "interface Queue exposes [enqueue] imports []\nenqueue = \\q, item -> q\n",
        ),
        (
            "PrioQueue.roc",
            "interface PrioQueue exposes [enqueue] imports []\nenqueue = \\q, item -> q\n",
        ),
        ("Modern.roc", modern),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let incoming = |path: &str, line| {
            runtime
                .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                    path: Some(path.into()),
                    line: Some(line),
                    column: Some(1),
                    ..Default::default()
                })))
                .expect("callers")
                .0
        };
        let main = [
            ("Pages.roc", 2, "blogPost", 9),
            ("Pages.roc", 5, "detail", 10),
            ("Pages.roc", 3, "home", 13),
            ("server.roc", 18, "success", 12),
        ];
        let arrive = [
            ("sim.roc", 2, "attempt", 18),
            ("Queue.roc", 2, "enqueue", 21),
            ("PrioQueue.roc", 2, "enqueue", 22),
        ];
        let parse = [
            ("Parser.roc", 8, "skip", 4),
            ("Parser.roc", 9, "parseNode", 5),
        ];
        for (file, source, owner, start, sites) in [
            ("server.roc", app, "main", 6, &main[..]),
            ("sim.roc", nested, "arrive", 16, &arrive[..]),
            ("Parser.roc", pipeline, "parse", 2, &parse[..]),
        ] {
            let outgoing = runtime
                .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                    path: Some(file.into()),
                    line: Some(start),
                    column: Some(1),
                    ..Default::default()
                })))
                .expect("outgoing calls")
                .0;
            assert_eq!(outgoing.mode, NavigationMode::Precise);
            assert_eq!(outgoing.matches.len(), sites.len());
            for &(path, line, name, site) in sites {
                let callers = incoming(path, line);
                // The second `skip` is a shadowing parameter in a damaged lambda.
                if name == "skip" {
                    assert_eq!(callers.mode, NavigationMode::PrecisePartial);
                    assert!(!callers.completeness.complete);
                } else {
                    assert_eq!(callers.mode, NavigationMode::Precise);
                }
                assert_eq!(callers.matches.len(), 1);
                let caller = &callers.matches[0];
                assert_eq!((caller.source_symbol.as_str(), caller.line), (owner, start));
                let call = outgoing
                    .matches
                    .iter()
                    .find(|hit| hit.target_symbol == name && hit.path == path)
                    .expect("outgoing edge");
                assert_eq!(call.line, line);
                for edge in [caller, call] {
                    assert_eq!(edge.call_line, Some(site));
                    assert_eq!(edge.call_column, Some(column_of(source, site, name)));
                }
            }
        }
        let passed = incoming("Pages.roc", 4);
        assert!(passed.matches.is_empty());
        assert_eq!(passed.mode, NavigationMode::PrecisePartial);
        assert!(!passed.completeness.complete);
        let render = incoming("Pages.roc", 6);
        assert_eq!(render.matches.len(), 1);
        let site = &render.matches[0];
        assert_eq!(site.source_symbol, "show");
        assert_eq!(site.call_line, Some(7));
        assert_eq!(site.call_column, Some(column_of(grouped, 7, "render")));
        let nested = incoming("sim.roc", 7);
        assert_eq!(nested.matches.len(), 1);
        assert_eq!(nested.matches[0].source_symbol, "attempt");
        assert_eq!(nested.matches[0].call_line, Some(4));
        let condition = incoming("Modern.roc", 2);
        assert!(condition.matches.is_empty());
        assert!(condition.completeness.complete);
    });
}

#[test]
fn roc_legacy_nested_calls_preserve_the_line_head_and_each_application() {
    let source = r#"interface Compare exposes [compare] imports []
compare = \x, y ->
    left = List.prepend (prepare x) first
    right = List.prepend (prepare y) first
    finish (combine left right) left right (List.len x) (List.len y)
prepare = \items -> items
combine = \a, b -> (a, b)
finish = \table, a, b, i, j -> table
pass = \x -> List.map prepare (prepare x)
resume = \xs, ys ->
    if List.first xs == Ok '^' then
        combine (List.dropFirst xs 1) ys
    else
        when List.first xs is
            Ok c if c == '.' ->
                combine xs ys
            _ -> combine
"#;
    with_indexed_files(&[("Compare.roc", source)], |server| {
        let outgoing = |line| {
            let answers = navigation_answers(
                server,
                &json!({"path":"Compare.roc","line":line,"column":1}),
            );
            let mut calls = answers[5].1["matches"]
                .as_array()
                .expect("calls")
                .iter()
                .map(|row| {
                    (
                        row["call_line"].as_u64(),
                        row["call_column"].as_u64(),
                        row["target_symbol"].clone(),
                    )
                })
                .collect::<Vec<_>>();
            calls.sort_by_key(|row| (row.0, row.1));
            calls
        };
        assert_eq!(
            outgoing(2),
            [
                (Some(3), Some(26), json!("prepare")),
                (Some(4), Some(27), json!("prepare")),
                (Some(5), Some(5), json!("finish")),
                (Some(5), Some(13), json!("combine")),
            ]
        );
        assert_eq!(outgoing(9), [(Some(9), Some(32), json!("prepare"))]);
        assert_eq!(
            outgoing(10),
            [
                (Some(12), Some(9), json!("combine")),
                (Some(16), Some(17), json!("combine")),
            ]
        );
    });
}

#[test]
fn roc_legacy_record_fields_keep_each_recursive_call_but_not_a_passed_value() {
    let source = r#"interface Tree exposes [fold] imports []
fold = \xs ->
    { xs, left: fold left, right: fold right, callback: fold }
"#;
    with_indexed_files(&[("Tree.roc", source)], |server| {
        let answers = navigation_answers(server, &json!({"path":"Tree.roc","line":2,"column":1}));
        for index in [4, 5] {
            let mut sites = answers[index].1["matches"]
                .as_array()
                .expect("calls")
                .iter()
                .map(|hit| (hit["call_line"].as_u64(), hit["call_column"].as_u64()))
                .collect::<Vec<_>>();
            sites.sort_unstable();
            assert_eq!(sites, [(Some(3), Some(17)), (Some(3), Some(35))]);
        }
    });
}

#[test]
fn roc_legacy_templates_call_only_the_heads_of_evaluated_interpolations() {
    let source = r#"interface Template exposes [emit] imports []
render = \value -> value
keep = \f, x -> x
emit = \left, right ->
    """
    render left
    \$(render right)
    $(render) $(keep render left)
    $(keep render (right))
    $(render left) $(render right)
    """
"#;
    with_indexed_files(&[("Template.roc", source)], |server| {
        let at = |line| {
            navigation_answers(
                server,
                &json!({"path":"Template.roc","line":line,"column":1}),
            )
        };
        let render = at(2);
        let emit = at(4);
        let sites = [
            ("render", 10, 7),
            ("render", 10, 22),
            ("keep", 8, 17),
            ("keep", 9, 7),
        ];
        for (answer, expected) in [(&render[4].1, &sites[..2]), (&emit[5].1, &sites[..])] {
            let calls = answer["matches"].as_array().expect("calls");
            assert_eq!(calls.len(), expected.len());
            for &(name, line, column) in expected {
                assert!(calls.iter().any(|hit| hit["source_symbol"] == "emit"
                    && hit["target_symbol"] == name
                    && hit["call_line"] == line
                    && hit["call_column"] == column));
            }
        }
    });
}

#[test]
fn roc_legacy_boolean_calls_need_an_argument_and_an_unshadowed_target() {
    let source = r#"interface Checks exposes [accept] imports []
accept = \item -> item == 0 || test item
check = \item -> test item && allow item || item == 2
shadow = \test -> item == 0 || test item
pass = \item -> item == 0 || apply test item
test = \n -> n == 1
allow = \n -> n != 3
same = \x, y ->
    if test x == test y then Yes else No
bare = \x ->
    if x == test then Yes else No
"#;
    with_indexed_files(&[("Checks.roc", source)], |server| {
        let at =
            |line| navigation_answers(server, &json!({"path":"Checks.roc","line":line,"column":1}));
        let test = at(6);
        let mut callers = test[4].1["matches"]
            .as_array()
            .expect("incoming")
            .iter()
            .map(|row| row["source_symbol"].as_str().expect("caller"))
            .collect::<Vec<_>>();
        callers.sort_unstable();
        assert_eq!(callers, ["accept", "check", "same", "same"]);
        let check = at(3);
        let calls = check[5].1["matches"].as_array().expect("outgoing");
        assert_eq!(calls.len(), 2);
        assert!(
            calls
                .iter()
                .any(|row| row["target_symbol"] == "allow" && row["call_column"] == 31)
        );
    });
}

#[test]
fn roc_legacy_piped_list_keeps_both_calls_to_the_same_function() {
    let source = r#"interface Parser exposes [run] imports []
run =
    (x, y) <- get field (choose [decode "a", decode "b"])
        |> finish
    x
choose = \items -> items
decode = \s -> s
"#;
    with_indexed_files(&[("Parser.roc", source)], |server| {
        let at =
            |line| navigation_answers(server, &json!({"path":"Parser.roc","line":line,"column":1}));
        let run = at(2);
        let decode = at(7);
        let outgoing = run[5].1["matches"].as_array().expect("outgoing");
        let incoming = decode[4].1["matches"].as_array().expect("incoming");
        assert_eq!(incoming.len(), 2);
        assert!(outgoing.iter().any(|hit| hit["target_symbol"] == "choose"));
        let list = source.lines().nth(2).expect("list application");
        for (offset, _) in list.match_indices("decode") {
            for calls in [incoming, outgoing] {
                assert!(calls.iter().any(|hit| hit["source_symbol"] == "run"
                    && hit["target_symbol"] == "decode"
                    && hit["call_line"] == 3
                    && hit["call_column"] == offset + 1));
            }
        }
    });
}

#[test]
fn roc_legacy_tuple_arguments_are_references_not_calls() {
    let source = r#"interface Window exposes [run] imports []
run = \items ->
    when items is
        Ok elements ->
            when elements is
                _ ->
                    prevRange = (start, idx - 1)
                    updated = List.concat elements prevRange
                    if done then
                        (List.append updated (idx, idx), idx)
                    else
                        (updated, idx)
        _ -> ([], idx)
"#;
    with_indexed_files(&[("Window.roc", source)], |server| {
        let local = navigation_answers(server, &json!({"path":"Window.roc","line":8,"column":21}));
        let refs = local[2].1["matches"].as_array().expect("references");
        assert!(refs.iter().any(|site| site["line"] == 10));
        assert_eq!(local[4].1["matches"], json!([]));
        assert_eq!(local[4].1["completeness"]["complete"], true);
        let run = navigation_answers(server, &json!({"path":"Window.roc","line":2,"column":1}));
        assert!(
            !run[5].1["matches"]
                .as_array()
                .expect("outgoing calls")
                .iter()
                .any(|call| call["target_symbol"] == "updated")
        );
    });
}

#[test]
fn roc_legacy_recursive_calls_in_conditional_arms_are_visible_both_ways() {
    let source = r#"interface Traverse exposes [walk] imports []
walk = \items, i, j ->
    if i > 0 then
        Seq.push (walk items (i - 1) j) { item: i }
    else if j > 0 then
        Seq.push (walk items i (j - 1)) { item: j }
    else
        []
"#;
    with_indexed_files(&[("Traverse.roc", source)], |server| {
        let q = json!({"path":"Traverse.roc","line":2,"column":1});
        for (tool, answer) in navigation_answers(server, &q) {
            if matches!(tool, "incoming_calls" | "outgoing_calls") {
                let calls = answer["matches"].as_array().expect("recursive calls");
                let sites: Vec<_> = calls
                    .iter()
                    .map(|c| (&c["call_line"], &c["call_column"]))
                    .collect();
                assert_eq!(
                    sites,
                    [(&json!(4), &json!(19)), (&json!(6), &json!(19))],
                    "{tool}"
                );
            }
        }
    });
}

#[test]
fn roc_legacy_local_recursion_stays_separate_from_the_match_entry() {
    let source = r#"interface Retry exposes [run] imports []
run = \state, step, limit ->
    again : state -> (state, U64)
    again = \s ->
        (next, n) = step s
        if n > limit then
            again next
        else
            (next, n)
    when limit is
        0 -> (state, 0)
        _ -> again state
collect = \first, last ->
    advance = \current ->
        advance current
    advance first
repeat = \step ->
    advance = \item, values ->
        when step item is
            Stop -> values
            More m -> advance m.rest (List.append values m.val)
    \input -> advance input []
"#;
    with_indexed_files(&[("Retry.roc", source)], |server| {
        let calls = |line, column, tool: usize| {
            let answers = navigation_answers(
                server,
                &json!({"path":"Retry.roc","line":line,"column":column}),
            );
            let mut sites = answers[tool].1["matches"]
                .as_array()
                .expect("calls")
                .iter()
                .map(|row| json!([row["source_symbol"], row["target_symbol"], row["call_line"]]))
                .collect::<Vec<_>>();
            sites.sort_by_key(|row| row[2].as_u64());
            sites
        };
        let retry = json!(["again", "again", 7]);
        let entry = json!(["run", "again", 12]);
        assert_eq!(calls(4, 5, 4), [retry.clone(), entry.clone()]);
        assert_eq!(calls(4, 5, 5), [json!(["again", "step", 5]), retry]);
        assert_eq!(calls(2, 1, 5), [entry]);
        assert_eq!(calls(14, 5, 5), [json!(["advance", "advance", 15])]);
        assert_eq!(calls(13, 1, 5), [json!(["collect", "advance", 16])]);
        let inner = json!(["advance", "advance", 21]);
        let outer = json!(["repeat", "advance", 22]);
        assert_eq!(calls(18, 5, 4), [inner.clone(), outer.clone()]);
        assert_eq!(calls(18, 5, 5), [inner]);
        assert_eq!(calls(17, 1, 5), [outer]);
    });
}

#[test]
fn roc_legacy_continuation_keeps_the_outline_and_passes_the_handler_without_calling_it() {
    use crate::mcp::types::DocumentSymbolsParams;

    let source = r#"app "demo" packages { pf: "https://example.org/task" } imports [pf.Task] provides [main] to pf
log = \msg, val -> appendToFile "x" msg
appendToFile = \path, msg ->
    newBytes = Str.toUtf8 msg
    Task.await (File.readBytes path) \existingBytes ->
        File.writeBytes path (List.concat newBytes existingBytes)

main =
    Task.onErr
        (log "value" 42)
        handleErr

handleErr = \err ->
    Stdout.line "error"
"#;
    let files = [
        ("logger/main.roc", source),
        ("docs/logger/main.roc", source),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        for (path, _) in files {
            let outline = runtime
                .block_on(server.document_symbols(Parameters(DocumentSymbolsParams {
                    path: path.into(),
                    ..Default::default()
                })))
                .expect("outline after continuation")
                .0;
            let symbols = outline.symbols.iter().map(|s| {
                (
                    s.symbol.as_str(),
                    s.kind.as_str(),
                    s.line,
                    s.column,
                    s.end_line,
                )
            });
            assert_eq!(
                symbols.collect::<Vec<_>>(),
                [
                    ("log", "function", 2, 1, Some(2)),
                    ("appendToFile", "function", 3, 1, Some(6)),
                    ("main", "const", 8, 1, Some(11)),
                    ("handleErr", "function", 13, 1, Some(14)),
                ]
            );
            let query = json!({"path":path,"line":11,"column":9});
            let answers: BTreeMap<_, _> = navigation_answers(server, &query).into_iter().collect();
            let definition = &answers["go_to_definition"];
            assert_eq!(definition["mode"], "precise");
            let hits = definition["matches"]
                .as_array()
                .expect("handler definition");
            assert_eq!(hits.len(), 1);
            assert_eq!(hits[0]["path"], path);
            assert_eq!(hits[0]["line"], 13);
            assert_eq!(hits[0]["column"], 1);
            assert_eq!(
                answers["incoming_calls"]["matches"],
                json!([]),
                "handler is an argument"
            );
            let main = navigation_answers(server, &json!({"path":path,"line":8,"column":1}));
            let log = navigation_answers(server, &json!({"path":path,"line":10,"column":10}));
            for result in [&main[5].1, &log[4].1] {
                let calls = result["matches"].as_array().expect("logger calls");
                assert_eq!(calls.len(), 1, "{result}");
                assert_eq!(calls[0]["source_symbol"], "main");
                assert_eq!(calls[0]["target_symbol"], "log");
                assert_eq!(calls[0]["call_path"], path);
                assert_eq!(calls[0]["call_line"], 10);
                assert_eq!(calls[0]["call_column"], 10);
            }
        }
    });
}

#[test]
fn roc_legacy_value_owns_the_nested_call_after_its_first_expression() {
    let source = r#"interface Demo exposes [job] imports [Task]
log = \msg, val -> val
job =
    log "first"
    Task.onErr
        (log "second" 42)
        handler
handler = \err -> log "other" err
"#;
    with_indexed_files(&[("Demo.roc", source)], |server| {
        let job = navigation_answers(server, &json!({"path":"Demo.roc","line":3,"column":1}));
        let calls = job[5].1["matches"].as_array().expect("outgoing calls");
        let lines: Vec<_> = calls.iter().map(|c| &c["call_line"]).collect();
        assert_eq!(lines, [&json!(4), &json!(6)]);
    });
}

#[test]
fn roc_legacy_initializer_calls_accept_an_indented_multiline_literal() {
    let source = r#"interface Demo exposes [parse] imports []
parse = \text -> text
expect
    result = parse "short"
    result == "short"
expect
    result = parse
        """
        long
        """
    result == "long"
expect
    handler = parse
    "separate" == "separate"
expect
    result = apply parse
        "argument"
    result == "argument"
"#;
    with_indexed_files(&[("Demo.roc", source)], |server| {
        let answers = navigation_answers(server, &json!({"path":"Demo.roc","line":2,"column":1}));
        let calls = answers[4].1["matches"].as_array().expect("incoming calls");
        let lines: Vec<_> = calls.iter().map(|c| &c["call_line"]).collect();
        assert_eq!(lines, [&json!(4), &json!(7)]);
    });
}

#[test]
fn roc_legacy_local_initializers_belong_to_the_enclosing_value() {
    let steps = r#"interface Steps exposes [start, advance] imports []
start = \seed -> seed
advance = \state, f -> f state
"#;
    let source = r#"interface Demo exposes [job] imports [Steps]
job =
    seed = Steps.start 7
    sample seed Steps.advance 2
sample = \initial, f, count ->
    (first, x) = Steps.advance initial f
    (second, y) = Steps.advance first f
    (second, x, y)
"#;
    with_indexed_files(&[("Steps.roc", steps), ("Demo.roc", source)], |server| {
        for (line, caller, sites) in [(2, "job", &[3][..]), (3, "sample", &[6, 7][..])] {
            let answers =
                navigation_answers(server, &json!({"path":"Steps.roc","line":line,"column":1}));
            let calls = answers[4].1["matches"].as_array().expect("incoming calls");
            assert_eq!(calls.len(), sites.len(), "{calls:?}");
            for (call, site) in calls.iter().zip(sites) {
                assert_eq!(call["call_line"], *site);
                assert_eq!(call["source_symbol"], caller);
            }
        }
    });
}

#[test]
fn roc_legacy_backpasses_call_the_head_and_keep_the_indented_owner() {
    let steps = r#"interface Steps exposes [run, action] imports []
run = \label, callback, next -> next (callback label)
action = \value -> value
"#;
    let source = r#"interface Demo exposes [job] imports [Steps]
job =
    first <- Steps.run "build" Steps.action
    second <- Steps.run "test" Steps.action
    (item, tail) <- Steps.run "combine" Steps.action
    (body, _) <- Steps.run "package" Steps.action
    _ <- Steps.run "release" Steps.action
    second
other = Steps.run
"#;
    with_indexed_files(&[("Steps.roc", steps), ("Demo.roc", source)], |server| {
        let job = navigation_answers(server, &json!({"path":"Demo.roc","line":2,"column":1}));
        let run = navigation_answers(server, &json!({"path":"Steps.roc","line":2,"column":1}));
        for result in [&run[4].1, &job[5].1] {
            let calls = result["matches"].as_array().expect("step calls");
            assert_eq!(calls.len(), 5, "{result}");
            for (call, site) in calls.iter().zip(3..=7) {
                assert_eq!(call["source_symbol"], "job");
                assert_eq!(call["target_symbol"], "run");
                assert_eq!(call["call_line"], site);
                assert_eq!(call["call_column"], column_of(source, site, "run"));
            }
        }
    });
}

#[test]
fn roc_record_builders_call_the_combiner_but_exports_and_values_do_not() {
    let result = "src/Pg/Result.roc";
    let app = "examples/query.roc";
    // Exercise both orders in the per-file call cache: tag pattern first and builder first.
    let source = r#"app [read, write] { pg: "../src/main.roc" }
import pg.Pg.Result
Row : [Entry(U64)]
read : Row -> _
read = |row| match row {
    Entry(n) => { Pg.Result.combine <- x: n, y: Pg.Result.combine }
}
write : Row -> _
write = |row|
    { Pg.Result.combine <-
        x: 1,
        y: match row { Entry(n) => n },
    }
"#;
    let files = [
        ("src/main.roc", "package [Pg.Result] {}\n"),
        (
            result,
            "module [combine]\nmap2 = |a, b, f| f(a, b)\ncombine = map2\n",
        ),
        (app, source),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let references = runtime
            .block_on(server.find_references(Parameters(FindReferencesParams {
                path: Some(result.to_owned()),
                line: Some(3),
                column: Some(1),
                include_definition: Some(false),
                ..Default::default()
            })))
            .expect("uses of combine")
            .0;
        assert_eq!(references.total_matches, 4);
        let incoming = runtime
            .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                path: Some(result.to_owned()),
                line: Some(3),
                column: Some(1),
                ..Default::default()
            })))
            .expect("callers of combine")
            .0;
        assert_eq!(incoming.mode, NavigationMode::Precise);
        assert_eq!(incoming.matches.len(), 2);
        for (caller, line, site) in [("read", 5, 6), ("write", 9, 10)] {
            let outgoing = runtime
                .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                    path: Some(app.to_owned()),
                    line: Some(line),
                    column: Some(1),
                    ..Default::default()
                })))
                .expect("calls in the builder's function")
                .0;
            assert_eq!(outgoing.mode, NavigationMode::Precise);
            assert_eq!(outgoing.matches.len(), 1);
            let call = &outgoing.matches[0];
            assert_eq!((call.path.as_str(), call.line), (result, 3));
            let incoming = incoming
                .matches
                .iter()
                .find(|hit| hit.source_symbol == caller)
                .expect("caller");
            let column = column_of(source, site, "combine <-");
            for hit in [incoming, call] {
                assert_eq!(hit.target_symbol, "combine");
                assert_eq!(hit.call_path.as_deref(), Some(app));
                assert_eq!((hit.call_line, hit.call_column), (Some(site), Some(column)));
                assert_eq!(hit.call_end_column, Some(column + "combine".len()));
            }
        }
    });
}

#[test]
fn roc_builder_suffix_calls_map2_without_taking_over_the_type_name() {
    let source = "Builder := [].{ map2 = |a, b, f| f(a, b) }\n\
                  pair = |a, b| { a, b }.Builder\n\
                  single = |a| { x: a }.Builder\n";
    let path = "Builder.roc";
    with_indexed_files(&[(path, source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let incoming = runtime
            .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                path: Some(path.to_owned()),
                line: Some(1),
                column: Some(column_of(source, 1, "map2")),
                ..Default::default()
            })))
            .expect("implicit calls")
            .0;
        assert_eq!(incoming.matches.len(), 1);
        let call = &incoming.matches[0];
        assert_eq!(call.source_symbol, "pair");
        let dot = column_of(source, 2, ".Builder");
        assert_eq!((call.call_line, call.call_column), (Some(2), Some(dot)));
        assert_eq!(call.call_end_column, Some(dot + 1));
    });
}

#[test]
fn nim_forward_declaration_does_not_hide_the_selected_body() {
    let source = "proc report*(n: int)\nproc emit(n: int) = discard\nproc report*(n: int) =\n  emit(n)\nproc run() = report(1)\n";
    with_indexed_files(&[("log.nim", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let body = runtime
            .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                path: Some("log.nim".into()),
                line: Some(3),
                column: Some(8),
                ..Default::default()
            })))
            .expect("report body")
            .0;
        assert_eq!(body.matches.len(), 1);
        let call = &body.matches[0];
        assert_eq!(
            (call.call_line, call.target_symbol.as_str()),
            (Some(4), "emit")
        );
        for line in [1, 3] {
            let uses = runtime
                .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                    path: Some("log.nim".into()),
                    line: Some(line),
                    column: Some(6),
                    ..Default::default()
                })))
                .expect("shared callers")
                .0;
            assert_eq!(uses.matches.len(), 1);
            assert_eq!(uses.matches[0].call_line, Some(5));
        }
    });
}

#[test]
fn nim_conditional_fields_share_uses_but_keep_their_own_definition_targets() {
    let source = "when defined(linux):
  type Info* = object
    device*: int
else:
  type Info* = object
    device*: int
proc read(info: Info): int = info.device
";
    with_indexed_files(&[("info.nim", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let definition = |params| {
            runtime
                .block_on(server.go_to_definition(Parameters(params)))
                .expect("field definition")
                .0
                .matches
        };
        let rows = definition(GoToDefinitionParams {
            path: Some("info.nim".into()),
            line: Some(7),
            column: Some(column_of(source, 7, "device")),
            ..Default::default()
        });
        assert_eq!(rows.iter().map(|row| row.line).collect::<Vec<_>>(), [3, 6]);
        assert_ne!(rows[0].stable_symbol_id, rows[1].stable_symbol_id);
        for row in rows {
            let selected = definition(GoToDefinitionParams {
                target: row.target_ref,
                ..Default::default()
            });
            assert_eq!(selected.len(), 1);
            assert_eq!(selected[0].line, row.line);
            assert_eq!(selected[0].stable_symbol_id, row.stable_symbol_id);
        }
    });
}

#[test]
fn nim_receiver_calls_are_not_qualified_values_or_field_reads() {
    let tree = "type Node* = ref object
  child*: Node
proc visit*(node: Node): seq[int] =
  for item in node.child.visit:
    discard
  for item in node.visit:
    discard
";
    let app = "import tree as lib
type Box = object
  visit: seq[int]
proc run(node: lib.Node, box: Box): lib.Node =
  let bare = visit
  let qualified = lib.visit
  for item in box.visit:
    discard
  discard lib.visit(node)
  discard node.visit
  result = node
  discard result.visit
";
    with_indexed_files(&[("app.nim", app), ("tree.nim", tree)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let callers = |path: &str, column| {
            let incoming = runtime
                .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                    path: Some(path.to_owned()),
                    line: Some(3),
                    column: Some(column),
                    ..Default::default()
                })))
                .expect("callers of visit")
                .0;
            assert_eq!(incoming.mode, NavigationMode::Precise);
            incoming.matches
        };
        assert!(callers("app.nim", 3).is_empty(), "visit is a field here");
        let routine = callers("tree.nim", 6);
        let calls = routine.iter().map(|call| {
            (
                call.source_symbol.as_str(),
                call.call_line,
                call.call_column,
            )
        });
        assert_eq!(
            calls.collect::<Vec<_>>(),
            [
                ("run", Some(9), Some(15)),
                ("run", Some(10), Some(16)),
                ("run", Some(12), Some(18)),
                ("visit", Some(4), Some(26)),
                ("visit", Some(6), Some(20)),
            ]
        );
        for (path, line, expected) in [("tree.nim", 3, &[4, 6][..]), ("app.nim", 4, &[9, 10, 12])] {
            let outgoing = runtime
                .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                    path: Some(path.to_owned()),
                    line: Some(line),
                    column: Some(6),
                    ..Default::default()
                })))
                .expect("outgoing calls")
                .0;
            assert_eq!(outgoing.mode, NavigationMode::Precise);
            let calls = outgoing
                .matches
                .iter()
                .map(|call| (call.path.as_str(), call.line, call.call_line));
            assert_eq!(
                calls.collect::<Vec<_>>(),
                expected
                    .iter()
                    .map(|&at| ("tree.nim", 3, Some(at)))
                    .collect::<Vec<_>>()
            );
        }
    });
}

#[test]
fn nim_generic_calls_keep_the_selected_routine_separate_from_result_indexing() {
    let ops = "proc split*[T](n: int, keep = true): seq[T] = discard
type Chunk* = object
proc fetch*[T](x: T): Chunk = discard
proc fetch*(x: int): Chunk = discard
proc `[]`*(c: Chunk, i: int): int = i
";
    let app = "import ops
proc read[T](n: int, handlers: seq[proc (x: int)]) =
  let callback = split[int]
  let qualified = ops.split[int]
  handlers[0](n)
  discard split[T](n, false)[0]
  discard ops.split[seq[int]](n)
  discard n.split[:int]()
  discard fetch[int](n)[0]
";
    with_indexed_files(&[("app.nim", app), ("ops.nim", ops)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let incoming = runtime
            .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                path: Some("ops.nim".into()),
                line: Some(1),
                column: Some(6),
                ..Default::default()
            })))
            .expect("callers of split")
            .0;
        assert_eq!(incoming.mode, NavigationMode::Precise);
        let callers = incoming
            .matches
            .iter()
            .map(|call| (call.line, call.call_line));
        assert_eq!(
            callers.collect::<Vec<_>>(),
            [(2, Some(6)), (2, Some(7)), (2, Some(8))]
        );
        let outgoing = runtime
            .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                path: Some("app.nim".into()),
                line: Some(2),
                column: Some(6),
                ..Default::default()
            })))
            .expect("calls in read")
            .0;
        assert_eq!(outgoing.mode, NavigationMode::Precise);
        let calls = outgoing.matches.iter().map(|call| {
            (
                call.target_symbol.as_str(),
                call.line,
                call.call_line,
                call.call_column,
            )
        });
        assert_eq!(
            calls.collect::<Vec<_>>(),
            [
                ("split", 1, Some(6), Some(11)),
                ("split", 1, Some(7), Some(15)),
                ("split", 1, Some(8), Some(13)),
                ("fetch", 3, Some(9), Some(11)),
                ("[]", 5, Some(9), Some(24)),
            ]
        );
    });
}

#[test]
fn nim_command_calls_keep_their_enclosing_routine() {
    let source = "type Row = object
  count: int
proc emit(n: int) = discard
proc alignTable(row: Row) =
  template doCol(c: int): untyped =
    emit c
  let callback = emit
  for c in 0 ..< row.count: doCol c
  if row.count > 0:
    doCol row.count - 1
template `!!`(n: int, msg: string) = discard
proc check(row: Row) =
  if row.count == 0: row.count !! \"empty\"
type Level = range[0 .. 8]
proc convert(n: int): Level =
  let direct: Level = Level(n)
  discard 0.Level
  n.Level
";
    with_indexed_files(&[("table.nim", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        for (caller, from, callee, to, sites) in [
            ("alignTable", 4, "doCol", 5, &[8, 10][..]),
            ("doCol", 5, "emit", 3, &[6]),
            ("check", 12, "!!", 11, &[13]),
            ("convert", 15, "Level", 14, &[16, 17, 18]),
        ] {
            let incoming = runtime
                .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                    path: Some("table.nim".into()),
                    line: Some(to),
                    column: Some(column_of(source, to, callee)),
                    ..Default::default()
                })))
                .expect("command callers")
                .0;
            let outgoing = runtime
                .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                    path: Some("table.nim".into()),
                    line: Some(from),
                    column: Some(column_of(source, from, caller)),
                    ..Default::default()
                })))
                .expect("command callees")
                .0;
            assert_eq!(incoming.mode, NavigationMode::Precise);
            assert_eq!(outgoing.mode, NavigationMode::Precise);
            for (matches, definition) in [(incoming.matches, from), (outgoing.matches, to)] {
                assert_eq!(matches.len(), sites.len(), "{caller} -> {callee}");
                for (call, &line) in matches.iter().zip(sites) {
                    assert_eq!(call.source_symbol, caller);
                    assert_eq!(call.target_symbol, callee);
                    assert_eq!(call.line, definition);
                    assert_eq!(call.call_line, Some(line));
                    let text = source.lines().nth(line - 1).expect("call line");
                    assert_eq!(
                        call.call_column,
                        Some(text.rfind(callee).expect("callee") + 1)
                    );
                }
            }
        }
    });
}

#[test]
fn nim_unused_template_local_target_does_not_borrow_sibling_references() {
    let source = "template unpack(message, name, body) {.dirty.} =
  if message.len > 0:
    let name = message
    body
proc dispatch(message: string) =
  message.unpack(textDoc):
    discard textDoc
  message.unpack(textDoc):
    discard textDoc
  message.unpack(textDoc):
    discard
  message.unpack(textDoc):
    discard textDoc
    discard textDoc
";
    with_indexed_files(&[("app.nim", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let references = |params| {
            let answer = runtime
                .block_on(server.find_references(Parameters(params)))
                .expect("references to a template binding")
                .0;
            assert_eq!(answer.mode, NavigationMode::Precise);
            assert!(answer.completeness.complete);
            assert_eq!(answer.total_matches, answer.matches.len());
            answer
                .matches
                .iter()
                .map(|row| row.line)
                .collect::<Vec<_>>()
        };
        for (line, expected) in [(6, &[7][..]), (8, &[9]), (10, &[]), (12, &[13, 14])] {
            let column = column_of(source, line, "textDoc");
            let definition = runtime
                .block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                    path: Some("app.nim".to_owned()),
                    line: Some(line),
                    column: Some(column),
                    ..Default::default()
                })))
                .expect("select the injected local")
                .0;
            assert_eq!(definition.mode, NavigationMode::Precise);
            let binding = &definition.matches[0];
            assert_eq!((binding.line, binding.column), (line, column));
            let issued = |include_definition| {
                references(FindReferencesParams {
                    target: binding.target_ref.clone(),
                    include_definition: Some(include_definition),
                    ..Default::default()
                })
            };
            assert_eq!(issued(false), expected);
            if expected.is_empty() {
                assert_eq!(issued(true), [line]);
                let direct = references(FindReferencesParams {
                    path: Some("app.nim".to_owned()),
                    line: Some(line),
                    column: Some(column),
                    include_definition: Some(false),
                    ..Default::default()
                });
                assert!(direct.is_empty());
                let impact = runtime
                    .block_on(server.impact_bundle(Parameters(ImpactBundleParams {
                        target: binding.target_ref.clone(),
                        ..Default::default()
                    })))
                    .expect("impact of an unused local")
                    .0;
                assert_eq!(impact.references_mode, NavigationMode::Precise);
                assert!(impact.references_completeness.complete);
                assert!(impact.references.is_empty());
            }
        }
    });
}

#[test]
fn nim_bracket_calls_follow_the_selected_overload_in_both_directions() {
    let slice = "type MSlice* = object
proc `[]`*(ms: MSlice, i: int): char = 'a'
proc `[]=`*(ms: MSlice, i: int, c: char) = discard
proc `[]`*[T, U: Ordinal](ms: MSlice, s: HSlice[T, U]): MSlice = ms
";
    let file = "import mslice
type MFile* = object
  mslc*: MSlice
proc `[]`*[A,B](mf: MFile, s: HSlice[A,B]): MSlice = mf.mslc[s]
proc `[]`*(mf: MFile, i: int): char = mf.mslc[i]
proc `[]=`*(mf: MFile, i: int, c: char) = mf.mslc[i] = c
";
    with_indexed_files(&[("mslice.nim", slice), ("mfile.nim", file)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let hits = runtime
            .block_on(server.search_symbol(Parameters(SearchSymbolParams {
                query: "[]".to_owned(),
                ..Default::default()
            })))
            .expect("bracket operators")
            .0
            .matches;
        let operator = |path: &str, line| {
            hits.iter()
                .find(|hit| hit.path == path && hit.line == line)
                .expect("operator at line")
                .target_ref
                .clone()
        };
        for (from, to, site) in [(4, 4, "[s]"), (5, 2, "[i]"), (6, 3, "[i]")] {
            let outgoing = runtime
                .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                    target: operator("mfile.nim", from),
                    ..Default::default()
                })))
                .expect("bracket callee")
                .0;
            let incoming = runtime
                .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                    target: operator("mslice.nim", to),
                    ..Default::default()
                })))
                .expect("bracket caller")
                .0;
            assert_eq!(outgoing.mode, NavigationMode::Precise);
            assert_eq!(incoming.mode, NavigationMode::Precise);
            let column = column_of(file, from, site);
            for (matches, path, line) in [
                (outgoing.matches, "mslice.nim", to),
                (incoming.matches, "mfile.nim", from),
            ] {
                assert_eq!(matches.len(), 1, "{from} -> {to}");
                let call = &matches[0];
                assert_eq!((call.path.as_str(), call.line), (path, line));
                assert_eq!(
                    (call.call_line, call.call_column),
                    (Some(from), Some(column))
                );
                assert_eq!(call.call_end_column, Some(column + 1));
            }
        }
    });
}

#[test]
fn nim_operator_search_targets_keep_their_own_overload() {
    let source = concat!(
        "type TagRef = object\n",
        "type Node = object\n",
        "func `$`*(self: TagRef): string = \"tag\"\n",
        "func `$`*(self: Node): string = \"node\"\n",
        "func show(self: TagRef): string = $self\n",
        "func show(self: Node): string = $self\n",
        "proc `:=`*(x: var int, y: int): int = y\n",
        "proc assign(x: var int): int = x := 1\n",
    );
    with_indexed_files(&[("tag.nim", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime should start");
        let outgoing = runtime
            .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                symbol: Some("assign".to_owned()),
                ..Default::default()
            })))
            .expect("assignment operator")
            .0;
        assert_eq!(outgoing.matches.len(), 1);
        assert_eq!(outgoing.matches[0].target_symbol, ":=");
        let search = SearchSymbolParams {
            query: "$".to_owned(),
            path_regex: Some("^tag[.]nim$".to_owned()),
            ..Default::default()
        };
        let hits = runtime
            .block_on(server.search_symbol(Parameters(search)))
            .expect("search operator overloads")
            .0
            .matches;
        assert_eq!(hits.len(), 2);
        for hit in hits {
            assert_eq!((hit.symbol.as_str(), hit.column), ("`$`", Some(1)));
            let params = FindReferencesParams {
                target: hit.target_ref.clone(),
                include_definition: Some(false),
                ..Default::default()
            };
            let references = runtime
                .block_on(server.find_references(Parameters(params)))
                .expect("follow operator target")
                .0
                .matches;
            assert_eq!(references.len(), 1);
            assert_eq!(references[0].line, hit.line + 2);
            assert_eq!(references[0].precision.as_deref(), Some("precise"));
            let params = GoToDefinitionParams {
                target: hit.target_ref,
                ..Default::default()
            };
            let definitions = runtime
                .block_on(server.go_to_definition(Parameters(params)))
                .expect("locate operator name")
                .0
                .matches;
            assert_eq!(definitions.len(), 1);
            assert_eq!((definitions[0].line, definitions[0].column), (hit.line, 7));
            assert_eq!(definitions[0].precision.as_deref(), Some("precise"));
        }
    });
}

#[test]
fn kotlin_binding_prefixes_select_the_local_instead_of_the_enclosing_function() {
    let source = "fun page(): Int {\n    val items = 1\n    var selected = items\n    // val decoy\n    return selected\n}\nfun caller() = page()\n";
    with_indexed_files(&[("Page.kt", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        for (query, line, usage) in [
            ("val items", 2, 3),
            ("var selected", 3, 5),
            ("val decoy", 4, 0),
        ] {
            let hit = runtime
                .block_on(
                    server.search_text(Parameters(crate::mcp::types::SearchTextParams {
                        query: query.into(),
                        context_lines: Some(1),
                        ..Default::default()
                    })),
                )
                .expect("search declaration")
                .0
                .matches
                .remove(0);
            let answers = navigation_answers(server, &json!({"target": hit.target_ref}));
            if usage == 0 {
                assert_eq!(answers[0].1["matches"], json!([]));
                continue;
            }
            for (tool, answer) in &answers[..2] {
                let row = &answer["matches"][0];
                assert_eq!(row["line"], line, "{tool} {query}");
                assert_eq!(row["column"], 9);
            }
            let uses = answers[2].1["matches"].as_array().expect("references");
            assert_eq!(uses.len(), 2);
            assert_eq!(uses[1]["line"], usage);
        }
    });
}

#[test]
fn kotlin_labels_and_literals_are_distinct_from_interpolated_names() {
    let source = r#"fun log(value: Int) {
    println("value: $value")
    // value
    /* value */
    listOf(1).forEach value@{ return@value }
}"#;
    with_indexed_files(&[("Log.kt", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let hits = runtime
            .block_on(
                server.search_text(Parameters(crate::mcp::types::SearchTextParams {
                    query: "value".into(),
                    ..Default::default()
                })),
            )
            .expect("text search")
            .0;
        assert_eq!(hits.matches.len(), 7);
        for hit in hits.matches.iter().filter(|hit| hit.line != 1) {
            for question in [
                json!({"target":hit.target_ref}),
                json!({"path":hit.path, "line":hit.line, "column":hit.column}),
            ] {
                let answers = navigation_answers(server, &question);
                if hit.line != 2 || hit.column == 14 {
                    for (tool, answer) in answers {
                        assert_eq!(answer["matches"], json!([]), "{tool}: {question}");
                        assert_eq!(answer["target_selection"]["status"], "unresolved");
                    }
                } else {
                    assert_eq!(answers[0].1["matches"][0]["line"], 1);
                    assert_eq!(answers[0].1["matches"][0]["column"], 9);
                }
            }
        }
    });
}

#[test]
fn java_member_search_targets_do_not_select_the_receiver_or_caller() {
    let java = "class Item {\n    int id;\n    boolean valid() { return true; }\n    boolean check(Item it) { return it.valid() && it.id > 0; }\n}\n";
    let kotlin = "fun pick(x: String) = x\nfun pick(x: Int) = x\nfun takes(f: (Int) -> Any) {}\nfun run(item: Item?) { takes(::pick); item?.valid() }\n";
    with_indexed_files(&[("Item.java", java), ("App.kt", kotlin)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        for (source, query, name, line) in [
            (java, ".id", "id", 2),
            (java, ".valid() &&", "valid", 3),
            (java, "it.valid", "it", 4),
            (kotlin, "::pick", "pick", 2),
            (kotlin, "?.valid()", "valid", 3),
        ] {
            let search = crate::mcp::types::SearchTextParams {
                query: query.to_owned(),
                ..Default::default()
            };
            let hit = runtime
                .block_on(server.search_text(Parameters(search)))
                .expect("member search")
                .0
                .matches
                .remove(0);
            assert_eq!(hit.column, column_of(source, 4, query));
            for params in [
                GoToDefinitionParams {
                    target: hit.target_ref,
                    ..Default::default()
                },
                GoToDefinitionParams {
                    path: Some(hit.path),
                    line: Some(hit.line),
                    column: Some(hit.column),
                    ..Default::default()
                },
            ] {
                let answer = runtime
                    .block_on(server.go_to_definition(Parameters(params)))
                    .expect("follow member")
                    .0;
                assert_eq!(answer.matches.len(), 1, "{query}");
                let found = &answer.matches[0];
                assert_eq!((found.symbol.as_str(), found.line), (name, line), "{query}");
            }
        }
    });
}

#[test]
fn annotated_jvm_declarations_have_one_name_both_in_the_outline_and_in_the_index() {
    let java = "class A {\n@Deprecated\nstatic void send() { flush(); }\nvoid run() { send(); }\n\
                @Deprecated\nvoid save(int n) {} @Deprecated\nvoid save(String s) {}\n\
                void call() { save(1); save(\"s\"); }\nprivate boolean top, bottom;\nstatic void flush() {}\n}\n@interface Marker {}\n";
    let kotlin = "@Deprecated(\"old\")\nprivate fun show() { flush() }\nfun run() = show()\n\
                  @Deprecated(\"old\")\nfun echo(echo: Int) = echo\nfun call() = echo(1)\n\
                  @Deprecated(\"old\")\nfun wrap(): Int {\nfun wrap() = 3\nreturn wrap()\n}\nfun use() = wrap()\n\
                  @Deprecated(\"old\")\nannotation class Dispatcher\nfun flush() {}\n";
    with_indexed_files(&[("A.java", java), ("K.kt", kotlin)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime should start");
        for (name, kind, column) in [
            ("top", "field", 17),
            ("bottom", "field", 22),
            ("Marker", "interface", 12),
            ("Dispatcher", "class", 18),
        ] {
            let search = SearchSymbolParams {
                query: name.to_owned(),
                ..Default::default()
            };
            let found = runtime
                .block_on(server.search_symbol(Parameters(search)))
                .expect("search")
                .0;
            let params = GoToDefinitionParams {
                target: found.matches[0].target_ref.clone(),
                ..Default::default()
            };
            let answer = runtime
                .block_on(server.go_to_definition(Parameters(params)))
                .expect("definition")
                .0;
            let hit = &answer.matches[0];
            assert_eq!(hit.symbol, name);
            assert_eq!(hit.kind.as_deref(), Some(kind));
            assert_eq!(hit.column, column);
        }
        let references = |question: Value| {
            let params = serde_json::from_value(question).expect("a question is valid");
            let answer = runtime.block_on(server.find_references(Parameters(params)));
            serde_json::to_value(answer.expect("there should be an answer").0)
                .expect("an answer is JSON")
        };
        for (path, source, name, line, column, call) in [
            ("A.java", java, "send", 3, 13, 4),
            ("K.kt", kotlin, "show", 2, 13, 3),
        ] {
            let incoming = runtime
                .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                    path: Some(path.into()),
                    line: Some(line),
                    column: Some(column_of(source, line, "flush")),
                    ..Default::default()
                })))
                .expect("caller of flush")
                .0;
            let [caller] = incoming.matches.as_slice() else {
                panic!("expected one caller in {path}");
            };
            assert_eq!((caller.line, caller.column), (line, column), "{path}");
            let place = references(json!({"path": path, "line": line, "column": column}));
            assert_eq!(place["mode"], "precise");
            for question in [
                json!({"symbol": name}),
                json!({"symbol": name, "path": path}),
            ] {
                let answer = references(question.clone());
                assert_eq!(answer["mode"], "precise", "{question}");
                assert_eq!(answer["total_matches"], 2);
                assert_eq!(answer["matches"][0]["line"], line);
                assert_eq!(answer["matches"][0]["column"], column);
                assert_eq!(answer["matches"][1]["line"], call);
                assert_eq!(
                    answer["target_selection"]["selected_stable_symbol_id"],
                    place["target_selection"]["selected_stable_symbol_id"]
                );
            }
        }
        // The second annotation shares the first overload's line. Same-named parameters
        // and local functions must remain independently selectable.
        for (path, name, places) in [
            ("A.java", "save", [(6, 6), (7, 6)]),
            ("K.kt", "echo", [(5, 5), (5, 10)]),
            ("K.kt", "wrap", [(8, 5), (9, 5)]),
        ] {
            let answer = references(json!({"symbol": name, "path": path}));
            let selection = &answer["target_selection"];
            assert_eq!(selection["status"], "disambiguation_required");
            assert_eq!(selection["candidate_count"], 2);
            let mut ids = BTreeSet::new();
            for (index, (line, column)) in places.into_iter().enumerate() {
                let choice = &selection["candidates"][index];
                assert_eq!(choice["line"], line);
                assert_eq!(choice["column"], column);
                let at = references(json!({"path": path, "line": line, "column": column}));
                assert_eq!(at["matches"][0]["column"], column);
                assert_eq!(at["total_matches"], 2);
                let id = &at["target_selection"]["selected_stable_symbol_id"];
                assert!(ids.insert(id.as_str().expect("a selected symbol has an id").to_owned()));
            }
        }
        let outer = references(json!({"symbol": "wrap"}));
        assert_eq!(outer["mode"], "precise");
        assert_eq!(outer["matches"][1]["line"], 12);
        let search = SearchSymbolParams {
            query: "save".to_owned(),
            ..Default::default()
        };
        let found = runtime.block_on(server.search_symbol(Parameters(search)));
        let second = found
            .expect("the overloads should be found")
            .0
            .matches
            .into_iter()
            .find(|row| row.line == 6)
            .expect("the second annotation is on line 6");
        let answer = references(json!({"target": second.target_ref}));
        assert_eq!(answer["mode"], "precise");
        assert_eq!(answer["matches"][0]["line"], 7);
        assert_eq!(
            answer["matches"][1]["column"],
            column_of(java, 8, "save(\"s\"")
        );
    });
}

#[test]
fn java_new_calls_the_selected_constructor_but_still_references_the_class() {
    let files = [
        (
            "Timeout.java",
            concat!(
                "class Timeout {\n",
                "    public Timeout(int seconds) {}\n",
                "    public Timeout(String name) {}\n",
                "}\nclass Ready {}\n",
            ),
        ),
        (
            "Client.java",
            concat!(
                "class Client {\n    void poll() {\n",
                "        new Timeout(1);\n",
                "        new Timeout(\"job\"); new Ready();\n",
                "    }\n}\n",
            ),
        ),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let constructors = runtime
            .block_on(
                server.search_text(Parameters(crate::mcp::types::SearchTextParams {
                    query: "new Timeout(".into(),
                    ..Default::default()
                })),
            )
            .expect("constructor uses")
            .0;
        assert_eq!(constructors.matches.len(), 2);
        for (hit, expected) in constructors.matches.iter().zip([2, 3]) {
            for params in [
                GoToDefinitionParams {
                    target: hit.target_ref.clone(),
                    ..Default::default()
                },
                GoToDefinitionParams {
                    path: Some(hit.path.clone()),
                    line: Some(hit.line),
                    column: Some(hit.column),
                    ..Default::default()
                },
            ] {
                let found = runtime
                    .block_on(server.go_to_definition(Parameters(params)))
                    .expect("follow new")
                    .0;
                assert_eq!(found.matches.len(), 1);
                assert_eq!(
                    (found.matches[0].path.as_str(), found.matches[0].line),
                    ("Timeout.java", expected)
                );
            }
        }
        let incoming = |target| {
            runtime
                .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                    target,
                    ..Default::default()
                })))
                .expect("callers")
                .0
                .matches
                .iter()
                .map(|call| (call.call_line, call.call_column))
                .collect::<Vec<_>>()
        };
        let outgoing = runtime
            .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                path: Some("Client.java".to_owned()),
                line: Some(2),
                column: Some(10),
                ..Default::default()
            })))
            .expect("calls in poll")
            .0;
        let expected = [
            (3, 13, 2, 12, "constructor"),
            (4, 13, 3, 12, "constructor"),
            (4, 33, 5, 7, "class"),
        ];
        assert_eq!(outgoing.matches.len(), expected.len());
        for (call, (row, column, line, col, kind)) in outgoing.matches.iter().zip(expected) {
            let site = (Some(row), Some(column));
            assert_eq!((call.call_line, call.call_column), site);
            assert_eq!(call.line, line);
            assert_eq!(incoming(call.target_ref.clone()), [site]);
            let definition = runtime
                .block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                    target: call.target_ref.clone(),
                    ..Default::default()
                })))
                .expect("follow the outgoing target")
                .0;
            assert_eq!(definition.matches.len(), 1);
            let hit = &definition.matches[0];
            assert_eq!(hit.path, "Timeout.java");
            assert_eq!((hit.line, hit.kind.as_deref()), (line, Some(kind)));
            let from_cursor = runtime
                .block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                    path: Some("Client.java".to_owned()),
                    line: Some(row),
                    column: Some(column),
                    ..Default::default()
                })))
                .expect("constructor invocation")
                .0;
            assert_eq!(from_cursor.matches.len(), 1);
            let direct = &from_cursor.matches[0];
            assert_eq!(direct.path, "Timeout.java");
            assert_eq!((direct.line, direct.column), (line, col));
            assert_eq!(direct.kind.as_deref(), Some(kind));
            assert_eq!(incoming(direct.target_ref.clone()), [site]);
        }
        let uses = runtime
            .block_on(server.find_references(Parameters(FindReferencesParams {
                path: Some("Timeout.java".to_owned()),
                line: Some(1),
                column: Some(7),
                include_definition: Some(false),
                ..Default::default()
            })))
            .expect("class references")
            .0;
        let sites = uses.matches.iter().map(|hit| (hit.line, hit.column));
        assert_eq!(sites.collect::<Vec<_>>(), [(3, 13), (4, 13)]);
        assert!(incoming(uses.matches[0].target_ref.clone()).is_empty());
    });
}

#[test]
fn gradle_catalog_accessors_offer_local_keys_without_claiming_definitions() {
    use crate::mcp::types::{SearchPatternType, SearchTextParams};

    let app = "app/build.gradle.kts";
    let feature = "feature/settings/impl/build.gradle.kts";
    let kotlin = "feature/settings/impl/src/main/kotlin/SettingsDialog.kt";
    let catalog = "gradle/libs.versions.toml";
    let toml = r#"[libraries]
google-oss-licenses = "com.google.android.gms:play-services-oss-licenses:1"
# other-oss-licenses = "test:missing:1"
[plugins]
google-osslicenses = { id = "com.google.android.gms.oss-licenses-plugin", version = "1" }
"#;
    let files = [
        (catalog, toml),
        ("other/gradle/libs.versions.toml", toml),
        (
            app,
            "plugins {
    alias(libs.plugins.google.osslicenses)
    alias(libs.plugins.google.oss.licenses)
}",
        ),
        (
            feature,
            "dependencies {
    implementation(libs.google.oss.licenses); implementation(libs.other.oss.licenses)
    implementation(vendor.libs.google.oss.licenses)
}",
        ),
        (
            kotlin,
            "import com.google.android.gms.oss.licenses.OssLicensesMenuActivity
fun show() = OssLicensesMenuActivity::class.java
fun unrelated() = libs.google.oss.licenses",
        ),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let repository_id = server.known_workspaces().remove(0).repository_id;
        let sources = BTreeMap::from(files);
        let hits = runtime
            .block_on(server.search_text(Parameters(SearchTextParams {
                query: "OssLicensesMenuActivity|osslicenses|licenses".into(),
                pattern_type: Some(SearchPatternType::Regex),
                ..Default::default()
            })))
            .expect("find uses")
            .0;
        for (path, line, spelling, expected) in [
            (app, 2, "osslicenses", Some(("google-osslicenses", 5))),
            (
                feature,
                2,
                "google.oss.licenses",
                Some(("google-oss-licenses", 2)),
            ),
            (app, 3, "licenses", None), // Wrong catalog section.
            (feature, 2, "other.oss.licenses", None), // Comment only, next to a real alias.
            (feature, 3, "licenses", None), // Not the libs receiver.
            (kotlin, 1, "OssLicensesMenuActivity", None),
            (kotlin, 2, "OssLicensesMenuActivity", None),
            (kotlin, 3, "licenses", None),
        ] {
            let name = spelling.rsplit('.').next().expect("leaf name");
            let column = column_of(sources[path], line, spelling) + spelling.len() - name.len();
            let hit = hits
                .matches
                .iter()
                .find(|hit| hit.path == path && hit.line == line && hit.column == column)
                .expect("search hit at the selected name");
            for input in [
                json!({"path": path, "line": line, "column": column + 1}),
                json!({"target": hit.target_ref}),
            ] {
                let definition = serde_json::from_value(input.clone()).expect("definition params");
                let declaration = serde_json::from_value(input).expect("declaration params");
                let def = runtime
                    .block_on(server.go_to_definition(Parameters(definition)))
                    .expect("definition");
                let decl = runtime
                    .block_on(server.find_declarations(Parameters(declaration)))
                    .expect("declaration");
                for answer in [json!(def.0), json!(decl.0)] {
                    let Some((key, row)) = expected else {
                        assert_eq!(
                            answer["error_code"], "OUTSIDE_REPOSITORY",
                            "{path}:{line}:{column}"
                        );
                        assert_eq!(answer["completeness"]["complete"], true);
                        continue;
                    };
                    assert_eq!(answer["matches"], json!([]));
                    assert_eq!(answer["target_selection"]["status"], "unresolved");
                    assert_eq!(answer["target_selection"]["symbol_query"], name);
                    assert_eq!(answer["error_code"], "UNRESOLVED_NAME");
                    assert_eq!(answer["completeness"]["complete"], false);
                    let action = &answer["next_actions"][0];
                    assert_eq!(action["tool"], "search_text");
                    let params: SearchTextParams =
                        serde_json::from_value(action["arguments"].clone())
                            .expect("catalog search");
                    assert_eq!(params.query, key);
                    assert_ne!(params.pattern_type, Some(SearchPatternType::Regex));
                    assert_eq!(params.repository_id.as_ref(), Some(&repository_id));
                    let found = runtime
                        .block_on(server.search_text(Parameters(params)))
                        .expect("replay catalog search")
                        .0;
                    assert_eq!(found.matches.len(), 1);
                    assert_eq!(
                        (found.matches[0].path.as_str(), found.matches[0].line),
                        (catalog, row)
                    );
                }
            }
        }
    });
}

#[test]
fn kotlin_build_config_fields_offer_only_the_owning_modules_script() {
    use crate::mcp::types::{SearchPatternType, SearchTextParams};

    let path = "tools/benchmarks/src/main/kotlin/Utils.kt";
    let script = "tools/benchmarks/build.gradle.kts";
    let source = "package sample
import sample.benchmarks.BuildConfig
import java.io.ByteArrayOutputStream
val PACKAGE_NAME = buildString {
    append(BuildConfig.APP_FLAVOR_SUFFIX)
}
fun other() = BuildConfig.OTHER_MODULE
fun old() = BuildConfig.REMOVED
fun value() = BuildConfig.VALUE_ONLY";
    let foreign = "tools/benchmarks/src/main/kotlin/Foreign.kt";
    let files = [
        (path, source),
        (
            foreign,
            "import sample.app.BuildConfig\nfun foreign() = BuildConfig.APP_FLAVOR_SUFFIX",
        ),
        (
            script,
            r#"android {
    namespace = "sample.benchmarks"
    defaultConfig {
        buildConfigField(
            "String",
            "APP_FLAVOR_SUFFIX",
            "VALUE_ONLY"
        )
        /* buildConfigField("String", "REMOVED", "") */
    }
}"#,
        ),
        (
            "app/build.gradle.kts",
            r#"android {
    namespace = "sample.app"
    buildConfigField("String", "APP_FLAVOR_SUFFIX", "")
}"#,
        ),
        (
            "tools/build.gradle.kts",
            r#"android {
    namespace = "sample.benchmarks"
    buildConfigField("String", "OTHER_MODULE", "")
}"#,
        ),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let repository_id = server.known_workspaces().remove(0).repository_id;
        let field = "APP_FLAVOR_SUFFIX";
        let hits = runtime
            .block_on(server.search_text(Parameters(SearchTextParams {
                query: field.into(),
                ..Default::default()
            })))
            .expect("find generated field")
            .0;
        let hit = hits
            .matches
            .iter()
            .find(|hit| hit.path == path)
            .expect("use");
        for input in [
            json!({"path": path, "line": 5, "column": column_of(source, 5, field) + 1}),
            json!({"target": hit.target_ref}),
        ] {
            let definition = serde_json::from_value(input.clone()).expect("definition params");
            let declaration = serde_json::from_value(input).expect("declaration params");
            let def = runtime
                .block_on(server.go_to_definition(Parameters(definition)))
                .expect("definition");
            let decl = runtime
                .block_on(server.find_declarations(Parameters(declaration)))
                .expect("declaration");
            for answer in [json!(def.0), json!(decl.0)] {
                assert_eq!(answer["matches"], json!([]));
                assert_eq!(answer["target_selection"]["status"], "unresolved");
                assert_eq!(answer["error_code"], "UNRESOLVED_NAME");
                assert_eq!(answer["completeness"]["complete"], false);
                let action = &answer["next_actions"][0];
                assert_eq!(action["tool"], "search_text");
                let params: SearchTextParams =
                    serde_json::from_value(action["arguments"].clone()).expect("field search");
                assert_eq!(params.repository_id.as_ref(), Some(&repository_id));
                assert_eq!(params.query, field);
                assert_ne!(params.pattern_type, Some(SearchPatternType::Regex));
                assert_eq!(
                    (params.word, params.case_sensitive),
                    (Some(true), Some(true))
                );
                let found = runtime
                    .block_on(server.search_text(Parameters(params)))
                    .expect("replay field search")
                    .0;
                assert_eq!(found.matches.len(), 1);
                assert_eq!(
                    (found.matches[0].path.as_str(), found.matches[0].line),
                    (script, 6)
                );
            }
        }
        let sources = BTreeMap::from(files);
        let definition = |file: &str, line, name| {
            let params = GoToDefinitionParams {
                path: Some(file.to_owned()),
                line: Some(line),
                column: Some(column_of(sources[file], line, name)),
                ..Default::default()
            };
            let answer = runtime
                .block_on(server.go_to_definition(Parameters(params)))
                .expect("definition");
            json!(answer.0)
        };
        for (file, line, name) in [
            (path, 3, "ByteArrayOutputStream"),
            (path, 7, "OTHER_MODULE"),
            (path, 8, "REMOVED"),
            (path, 9, "VALUE_ONLY"),
            (foreign, 2, field),
        ] {
            let outside = definition(file, line, name);
            assert_eq!(outside["error_code"], "OUTSIDE_REPOSITORY", "{file}:{line}");
            assert_eq!(outside["completeness"]["complete"], true);
        }
        let local = definition(path, 4, "PACKAGE_NAME");
        assert_eq!(local["mode"], "precise");
        assert_eq!(local["matches"][0]["path"], path);
        assert_eq!(local["matches"][0]["line"], 4);
    });
}

#[test]
fn kotlin_generated_imports_offer_input_searches_only_for_project_packages() {
    let path = "app/src/main/kotlin/Screen.kt";
    let source = "package ui
import sample.options.keys.GeneratedOption
import vendor.model.GeneratedItem
fun current() = GeneratedOption.USE_GRID
fun other() = GeneratedItem.USE_GRID";
    let plugin = "buildSrc/Generate.kt";
    let catalog = "config/options.json";
    let files = [
        (path, source),
        (
            "options/Option.kt",
            "package sample.options\ninterface Option",
        ),
        (plugin, r#"val className = "GeneratedOption""#),
        (catalog, r#"[{"key":"use_grid"}]"#),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        for (line, name, expected) in [
            (2, "GeneratedOption", Some(plugin)),
            (3, "GeneratedItem", None),
            (4, "GeneratedOption", Some(plugin)),
            (4, "USE_GRID", Some(catalog)),
            (5, "GeneratedItem", None),
            (5, "USE_GRID", None),
        ] {
            let input = json!({"path":path, "line":line, "column":column_of(source, line, name)});
            for (_, answer) in navigation_answers(server, &input).into_iter().take(2) {
                let Some(expected) = expected else {
                    assert_eq!(answer["error_code"], "OUTSIDE_REPOSITORY");
                    continue;
                };
                assert_eq!(answer["completeness"]["complete"], false, "{name}");
                assert_eq!(answer["target_selection"]["status"], "unresolved");
                let action = &answer["next_actions"][0];
                assert_eq!(action["tool"], "search_text");
                let params = serde_json::from_value(action["arguments"].clone()).expect("search");
                let hits = runtime
                    .block_on(server.search_text(Parameters(params)))
                    .expect("check possible generator input")
                    .0;
                assert_eq!(hits.matches.len(), 1);
                assert_eq!(hits.matches[0].path, expected);
            }
        }
    });
}

#[test]
fn kotlin_view_binding_offers_only_the_owning_layout_and_direct_view_ids() {
    use crate::mcp::types::SearchTextParams;

    let path = "app/src/main/kotlin/ui/Orders.kt";
    let source = r#"package sample.ui
import sample.databinding.FragmentOrdersBinding
open class Base<T> { var binding: T? = null }
class Orders : Base<FragmentOrdersBinding?>() {
    fun create() = FragmentOrdersBinding.inflate(null)
    fun init() = binding!!.xsbHours.setDefaultValue(1)
    fun read() = binding!!.xsbHours.selectedNumber
    fun check() { binding!!.scbProcessing.isChecked = true }
    fun shadow(binding: String) = binding!!.xsbHours
    fun local() { val binding = ""; binding!!.scbProcessing }
    fun missing() = binding!!.removedView
    // binding!!.xsbHours
    fun text() = "FragmentOrdersBinding.inflate(null)"
    fun checked() = binding!!.scbProcessing.isChecked
}
class Other : Base<String>() { fun read() = binding!!.xsbHours }
"#;
    let layout = "app/src/main/res/layout/fragment_orders.xml";
    let xml = r#"<LinearLayout>
    <View android:id="@+id/xsb_hours" />
    <View android:id="@+id/scb_processing" />
    <View android:id="@+id/selected_number" />
    <!-- <View android:id="@+id/removed_view" /> -->
    <View android:tag="@+id/removed_view" />
</LinearLayout>"#;
    let build = "android { buildFeatures { viewBinding true }\n namespace 'sample' }";
    let files = [
        (path, source),
        ("app/build.gradle", build),
        (layout, xml),
        ("other/build.gradle", build),
        ("other/src/main/res/layout/fragment_orders.xml", xml),
        ("app/src/main/res/layout/another.xml", xml),
        ("missing/build.gradle", build),
        ("disabled/src/main/res/layout/fragment_orders.xml", xml),
        (
            "disabled/build.gradle.kts",
            r#"android { namespace = "sample"; buildFeatures { /* viewBinding = true */ viewBinding = false } }"#,
        ),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let workspace = server.known_workspaces().remove(0);
        let definition = |line, name| {
            let params = GoToDefinitionParams {
                path: Some(path.to_owned()),
                line: Some(line),
                column: Some(column_of(source, line, name) + 1),
                ..Default::default()
            };
            json!(
                runtime
                    .block_on(server.go_to_definition(Parameters(params)))
                    .expect("definition")
                    .0
            )
        };
        for (line, name, id) in [
            (5, "FragmentOrdersBinding", None),
            (6, "xsbHours", Some("xsb_hours")),
            (7, "xsbHours", Some("xsb_hours")),
            (8, "scbProcessing", Some("scb_processing")),
            (14, "scbProcessing", Some("scb_processing")),
        ] {
            let answer = definition(line, name);
            assert_eq!(answer["matches"], json!([]));
            assert_eq!(answer["target_selection"]["status"], "unresolved");
            assert_eq!(answer["error_code"], "UNRESOLVED_NAME");
            assert_eq!(answer["completeness"]["complete"], false);
            let action = &answer["next_actions"][0];
            let args = &action["arguments"];
            assert_eq!(args["repository_id"], workspace.repository_id);
            if let Some(id) = id {
                assert_eq!(action["tool"], "search_text");
                let params: SearchTextParams =
                    serde_json::from_value(args.clone()).expect("search");
                assert_eq!(params.query, id);
                let hits = runtime
                    .block_on(server.search_text(Parameters(params)))
                    .expect("ID search")
                    .0;
                assert_eq!(hits.matches.len(), 1);
                assert_eq!(hits.matches[0].path, layout);
            } else {
                assert_eq!(action["tool"], "list_files");
                let params = serde_json::from_value(args.clone()).expect("list");
                let list = runtime
                    .block_on(server.list_files(Parameters(params)))
                    .expect("layout")
                    .0;
                assert_eq!(list.files.len(), 1);
                assert_eq!(list.files[0].path, layout);
            }
        }
        assert_eq!(
            definition(7, "selectedNumber")["error_code"],
            "OUTSIDE_REPOSITORY"
        );
        for (file, text) in [
            (path, source.replace("import sample.", "import vendor.")),
            (path, source.replace("import sample.", "// import sample.")),
            ("missing/src/main/kotlin/Orders.kt", source.to_owned()),
            ("disabled/src/main/kotlin/Orders.kt", source.to_owned()),
        ] {
            let cursor = (6, column_of(&text, 6, "xsbHours"));
            assert!(
                FriggMcpServer::gradle_accessor_source(
                    &workspace.root,
                    file,
                    &text,
                    cursor,
                    "xsbHours",
                    None,
                )
                .is_none(),
                "{file}"
            );
        }
        for (line, name) in [
            (9, "xsbHours"),
            (10, "scbProcessing"),
            (11, "removedView"),
            (12, "xsbHours"),
            (13, "FragmentOrdersBinding"),
            (16, "xsbHours"),
        ] {
            let cursor = (line, column_of(source, line, name));
            assert!(
                FriggMcpServer::gradle_accessor_source(
                    &workspace.root,
                    path,
                    source,
                    cursor,
                    name,
                    None
                )
                .is_none(),
                "line {line}"
            );
        }
    });
}

#[test]
fn kotlin_view_binding_follows_the_indexed_holder_field_for_cursors_and_search_hits() {
    use crate::mcp::types::SearchTextParams;

    let path = "app/src/main/kotlin/ui/TaskPagingAdapter.kt";
    let class = "AdapterTasksCardViewListItemBinding";
    let source = r#"package sample.ui
import sample.databinding.AdapterTasksCardViewListItemBinding
class TaskPagingAdapter {
    fun create() = AdapterTasksCardViewListItemBinding.inflate(null)
    fun bind(holder: MyViewHolder) {
        holder.binding.sbEnable.isChecked = true
        holder.binding.sbEnable.setOnClickListener { }
        /*holder.binding.sbEnable.setOnClickListener { }*/
    }
    class MyViewHolder(val binding: AdapterTasksCardViewListItemBinding)
    class Other(val binding: String)
    fun wrong(holder: Other) = holder.binding.sbEnable
    fun missing(holder: MyViewHolder) = holder.binding.removedView
    class BodyHolder(value: AdapterTasksCardViewListItemBinding) { val binding: AdapterTasksCardViewListItemBinding = value }
    fun read(holder: BodyHolder, binding: String) = holder.binding.sbEnable
}
"#;
    let layout = "app/src/main/res/layout/adapter_tasks_card_view_list_item.xml";
    let xml = "<LinearLayout>\n<View android:id=\"@+id/sb_enable\" />\n</LinearLayout>";
    let build = "android { namespace 'sample'; buildFeatures { viewBinding true } }";
    let alias = "app/src/main/kotlin/ui/Aliased.kt";
    let aliased = r#"package sample.ui
import sample.databinding.AdapterTasksCardViewListItemBinding as RowBinding
class Aliased(val binding: RowBinding)
fun readAlias(holder: Aliased) = holder.binding.sbEnable
"#;
    let files = [
        (path, source),
        (alias, aliased),
        ("app/build.gradle", build),
        (layout, xml),
        ("app/src/main/res/layout/row.xml", xml),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let workspace = server.known_workspaces().remove(0);
        let sources = BTreeMap::from(files);
        let cursor = |file: &str, line, name: &str| {
            let column = column_of(sources[file], line, name);
            json!({"path": file, "line": line, "column": column})
        };
        let definition = |input: Value| {
            let params = serde_json::from_value(input).expect("definition params");
            json!(
                runtime
                    .block_on(server.go_to_definition(Parameters(params)))
                    .expect("definition")
                    .0
            )
        };
        for (name, lines) in [
            (class, [2, 4, 10]),
            ("sbEnable", [6, 7, 15]),
            (".sbEnable", [6, 7, 15]),
        ] {
            let hits = runtime
                .block_on(server.search_text(Parameters(SearchTextParams {
                    query: name.into(),
                    ..Default::default()
                })))
                .expect("find Kotlin uses")
                .0;
            for line in lines {
                let hit = hits
                    .matches
                    .iter()
                    .find(|hit| hit.path == path && hit.line == line)
                    .expect("use");
                let token = name.trim_start_matches('.');
                for input in [cursor(path, line, token), json!({"target": hit.target_ref})] {
                    let params = serde_json::from_value(input.clone()).expect("declaration params");
                    let decl = runtime
                        .block_on(server.find_declarations(Parameters(params)))
                        .expect("declaration");
                    for answer in [definition(input), json!(decl.0)] {
                        assert_eq!(answer["matches"], json!([]));
                        assert_eq!(answer["error_code"], "UNRESOLVED_NAME", "{line}: {answer}");
                        assert_eq!(answer["completeness"]["complete"], false);
                        let action = &answer["next_actions"][0];
                        let args = &action["arguments"];
                        assert_eq!(args["repository_id"], workspace.repository_id);
                        assert_eq!(args["path_regex"], format!("^{}$", regex::escape(layout)));
                        if name == class {
                            assert_eq!(action["tool"], "list_files");
                        } else {
                            assert_eq!(action["tool"], "search_text");
                            assert_eq!(args["query"], "sb_enable");
                        }
                    }
                }
            }
        }
        let field = definition(cursor(path, 7, "binding"));
        assert_eq!(field["mode"], "precise");
        assert_eq!(field["matches"][0]["line"], 10);
        let comment = definition(cursor(path, 8, "sbEnable"));
        assert!(!comment.to_string().contains("Android View Binding"));
        for (file, line, name) in [
            (path, 7, "setOnClickListener"),
            (path, 12, "sbEnable"),
            (path, 13, "removedView"),
            (alias, 2, class),
            (alias, 3, "RowBinding"),
            (alias, 4, "sbEnable"),
        ] {
            let answer = definition(cursor(file, line, name));
            assert_eq!(
                answer["error_code"], "OUTSIDE_REPOSITORY",
                "{file}:{line}: {answer}"
            );
        }
    });
}

#[test]
fn kotlin_compose_strings_offer_localized_values_in_the_imported_module() {
    let local = "app/src/commonMain/kotlin/Theme.kt";
    let foreign = "app/src/commonMain/kotlin/Foreign.kt";
    let source = "import sample.resources.*\nfun label() = Res.string.theme_auto\nfun text() = Res.string.theme_auto.getSync()";
    let other = "import sample.resources.*\nimport vendor.Res\nfun label() = Res.string.theme_auto";
    let xml = r#"<resources><string name="theme_auto">Auto</string></resources>"#;
    let default = "app/src/commonMain/composeResources/values/labels.xml";
    let localized = "app/src/commonMain/composeResources/values-de/labels.xml";
    let files = [
        (local, source),
        (foreign, other),
        (
            "app/build.gradle.kts",
            r#"compose.resources { packageOfResClass = "sample.resources" }"#,
        ),
        (default, xml),
        (localized, xml),
        (
            "other/src/commonMain/composeResources/values/labels.xml",
            xml,
        ),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let definition = |path: &str, text, line| {
            let params = GoToDefinitionParams {
                path: Some(path.to_owned()),
                line: Some(line),
                column: Some(column_of(text, line, "theme_auto")),
                ..Default::default()
            };
            json!(
                runtime
                    .block_on(server.go_to_definition(Parameters(params)))
                    .expect("definition")
                    .0
            )
        };
        let answer = definition(local, source, 2);
        assert_eq!(answer["error_code"], "UNRESOLVED_NAME");
        assert_eq!(answer["completeness"]["complete"], false);
        let action = &answer["next_actions"][0];
        assert_eq!(action["tool"], "search_text");
        let chained = definition(local, source, 3);
        assert_eq!(chained["error_code"], "UNRESOLVED_NAME");
        assert_eq!(
            &chained["next_actions"][0]["arguments"],
            &action["arguments"]
        );
        let params = serde_json::from_value(action["arguments"].clone()).expect("XML search");
        let hits = runtime
            .block_on(server.search_text(Parameters(params)))
            .expect("search")
            .0;
        let mut paths: Vec<_> = hits.matches.iter().map(|hit| hit.path.as_str()).collect();
        paths.sort_unstable();
        assert_eq!(paths, [localized, default]);
        assert_eq!(
            definition(foreign, other, 3)["error_code"],
            "OUTSIDE_REPOSITORY"
        );
    });
}

#[test]
fn kotlin_generated_proto_types_offer_a_literal_search_instead_of_an_outside_verdict() {
    use crate::mcp::types::{SearchPatternType, SearchTextParams};

    let path = "app/src/main/kotlin/Preferences.kt";
    let source = "package app.store
import androidx.datastore.core.DataStore
import app.model.Theme
fun read(value: ThemeProto) = when (value) {
    ThemeProto.THEME_DARK -> Theme.DARK
}
fun write(value: Theme) = when (value) {
    Theme.DARK -> ThemeProto.THEME_DARK
}
fun other() = ForeignProto.THEME_DARK
fun decoy() = ThemeProto.THEME_LIGHT
fun comment() = ThemeProto.THEME_OLD
fun readStore(data: DataStore<Preferences>) = data
fun unrelated(nested: Nested) = nested
fun PreferencesKt.Dsl.clear() {
    followedIds.clear()
}
fun reset(data: Preferences) = data.copy {
    followedIds.clear()
}
fun readMaps(data: List<Preferences>) = data.map {
    it.followedTopicIdsMap.keys
    it.viewedNewsResourceIdsMap.keys
}
fun migrated(after: Preferences) = after.followedTopicIdsMap
fun scalar(p: Preferences) = p.topicCountMap
fun removed(p: Preferences) = p.removedIdsMap
fun foreign(p: Preferences) = p.foreignIdsMap
fun missing(p: Preferences) = p.unrelatedMap
fun method(p: Preferences) = p.followedTopicIdsMap()
class Local(val followedIdsMap: Int)
fun local(value: Local) = value.followedIdsMap
";
    let schema = "wire/src/main/proto/data/theme.proto";
    let files = [
        (path, source),
        ("Theme.kt", "package app.model\nenum class Theme { DARK }"),
        (
            schema,
            r#"syntax = "proto3";
option java_package = "app.store";
option java_multiple_files = true;
enum ThemeProto {
  THEME_DARK = 0; /* THEME_OLD = 1; */
}
enum AnotherProto { THEME_LIGHT = 0; }
message Preferences {
  message Nested {}
  map<string, bool> followed_ids = 1;
  map<string, bool> followed_topic_ids = 2;
  map<string, bool> viewed_news_resource_ids = 3;
  int32 topic_count = 4;
  // map<string, bool> removed_ids = 5;
}
"#,
        ),
        (
            "other.proto",
            r#"package app.store; option java_package = "app.other";
option java_multiple_files = true; enum ForeignProto { THEME_DARK = 0; }
message Foreign { map<string, bool> foreign_ids = 1; }"#,
        ),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let definition = |line, name| {
            let params = GoToDefinitionParams {
                path: Some(path.to_owned()),
                line: Some(line),
                column: Some(column_of(source, line, name)),
                ..Default::default()
            };
            let answer = runtime
                .block_on(server.go_to_definition(Parameters(params)))
                .expect("definition");
            json!(answer.0)
        };
        for (line, name, row) in [
            (5, "ThemeProto", 4),
            (5, "THEME_DARK", 5),
            (8, "THEME_DARK", 5),
            (13, "Preferences", 8),
        ] {
            let answer = definition(line, name);
            assert_eq!(answer["matches"], json!([]));
            assert_eq!(answer["target_selection"]["status"], "unresolved");
            assert_eq!(answer["error_code"], "UNRESOLVED_NAME");
            assert_eq!(answer["completeness"]["complete"], false);
            let action = &answer["next_actions"][0];
            assert_eq!(action["tool"], "search_text");
            let params: SearchTextParams =
                serde_json::from_value(action["arguments"].clone()).expect("replayable search");
            assert_eq!(params.query, name);
            assert_ne!(params.pattern_type, Some(SearchPatternType::Regex));
            let hits = runtime
                .block_on(server.search_text(Parameters(params)))
                .expect("literal search")
                .0;
            assert!(
                hits.matches
                    .iter()
                    .any(|hit| hit.path == schema && hit.line == row)
            );
        }
        for (line, name, spelling, row) in [
            (15, "PreferencesKt", "Preferences", 8),
            (15, "Dsl", "Preferences", 8),
            (16, "followedIds", "followed_ids", 10),
            (19, "followedIds", "followed_ids", 10),
            (22, "followedTopicIdsMap", "followed_topic_ids", 11),
            (
                23,
                "viewedNewsResourceIdsMap",
                "viewed_news_resource_ids",
                12,
            ),
            (25, "followedTopicIdsMap", "followed_topic_ids", 11),
        ] {
            let answer = definition(line, name);
            assert_eq!(answer["matches"], json!([]));
            assert_eq!(answer["target_selection"]["status"], "unresolved");
            assert_eq!(
                answer["error_code"], "UNRESOLVED_NAME",
                "{name} at {line}: {answer}"
            );
            assert_eq!(answer["completeness"]["complete"], false);
            assert_eq!(answer["next_actions"][0]["arguments"]["query"], name);
            let params: SearchTextParams =
                serde_json::from_value(answer["next_actions"][1]["arguments"].clone())
                    .expect("schema search");
            assert_eq!(params.query, spelling);
            assert_eq!(params.glob.as_deref(), Some("*.proto"));
            assert_ne!(params.pattern_type, Some(SearchPatternType::Regex));
            assert_eq!(
                (params.word, params.case_sensitive),
                (Some(true), Some(true))
            );
            let hits = runtime
                .block_on(server.search_text(Parameters(params)))
                .expect("replay schema search")
                .0;
            assert_eq!(hits.matches.len(), 1);
            assert_eq!(hits.matches[0].path, schema);
            assert_eq!(hits.matches[0].line, row);
        }
        let domain = definition(8, "DARK");
        assert_eq!(domain["mode"], "precise");
        assert_eq!(domain["matches"][0]["path"], "Theme.kt");
        assert_eq!(domain["matches"][0]["symbol"], "DARK");
        let local = definition(32, "followedIdsMap");
        assert_eq!(local["mode"], "precise");
        assert_eq!(local["matches"][0]["line"], 31);
        for (line, name) in [
            (2, "DataStore"),
            (10, "ForeignProto"),
            (10, "THEME_DARK"),
            (11, "THEME_LIGHT"),
            (12, "THEME_OLD"),
            (14, "Nested"),
            (26, "topicCountMap"),
            (27, "removedIdsMap"),
            (28, "foreignIdsMap"),
            (29, "unrelatedMap"),
            (30, "followedTopicIdsMap"),
        ] {
            let outside = definition(line, name);
            assert_eq!(outside["error_code"], "OUTSIDE_REPOSITORY", "{name}");
            assert_eq!(outside["completeness"]["complete"], true, "{name}");
        }
    });
}

#[test]
fn kotlin_resource_recovery_lists_files_without_claiming_a_definition() {
    let path = "app/src/main/kotlin/Screen.kt";
    let source = "package app.ui
import app.R
import app.R.drawable
import app.R.layout as screens
fun show() = listOf(R.string.badge, R.drawable.badge)
fun system() = android.R.drawable.badge
fun back() = Icons.Filled.ArrowBack
fun qualified() = app.ui.R.drawable.badge
fun imported() = drawable.badge
fun unrelated() = layout.badge
";
    let icon = "app/src/main/res/drawable/badge.xml";
    let dark = "app/src/main/res/drawable-night/badge.xml";
    let files = [
        (path, source),
        (icon, "<vector />"),
        (dark, "<vector />"),
        ("app/src/main/res/layout/badge.xml", "<View />"),
        ("app/src/main/res/drawable/badge_alt.xml", "<vector />"),
        ("app/src/main/res/drawableExtra/badge.xml", "<vector />"),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let repository_id = server.known_workspaces().remove(0).repository_id;
        let hits = runtime
            .block_on(
                server.search_text(Parameters(crate::mcp::types::SearchTextParams {
                    query: "badge".into(),
                    ..Default::default()
                })),
            )
            .expect("find both resources on one line")
            .0;
        let mut questions = Vec::new();
        for (line, token) in [
            (5, "R.drawable.badge"),
            (5, "R.string.badge"),
            (6, "android.R.drawable.badge"),
            (7, "ArrowBack"),
            (8, "app.ui.R.drawable.badge"),
            (9, "drawable.badge"),
            (10, "layout.badge"),
        ] {
            let column = column_of(source, line, token) + token.len() - 2;
            questions.push((token, json!({"path": path, "line": line, "column": column})));
            if let Some(offset) = token.rfind("badge") {
                let start = column_of(source, line, token) + offset;
                let hit = hits
                    .matches
                    .iter()
                    .find(|m| m.line == line && m.column == start)
                    .expect("resource name at the requested column");
                questions.push((token, json!({"target": hit.target_ref})));
            }
        }
        for (token, cursor) in questions {
            let definition = serde_json::from_value(cursor.clone()).expect("definition params");
            let declaration = serde_json::from_value(cursor).expect("declaration params");
            let def = runtime
                .block_on(server.go_to_definition(Parameters(definition)))
                .expect("definition");
            let decl = runtime
                .block_on(server.find_declarations(Parameters(declaration)))
                .expect("declaration");
            for answer in [json!(def.0), json!(decl.0)] {
                let actions = &answer["next_actions"];
                if !matches!(
                    token,
                    "R.drawable.badge" | "app.ui.R.drawable.badge" | "drawable.badge"
                ) {
                    assert!(
                        actions
                            .as_array()
                            .into_iter()
                            .flatten()
                            .all(|a| a["tool"] != "list_files"),
                        "{token}"
                    );
                    if token == "R.string.badge" {
                        assert_eq!(actions[0]["tool"], "search_text");
                        assert_eq!(actions[0]["arguments"]["query"], "badge");
                    }
                    continue;
                }
                assert_eq!(answer["matches"], json!([]));
                assert_eq!(answer["target_selection"]["status"], "unresolved");
                assert_eq!(answer["completeness"]["complete"], false);
                assert_eq!(actions[0]["tool"], "list_files");
                let params: ListFilesParams =
                    serde_json::from_value(actions[0]["arguments"].clone())
                        .expect("replayable list_files");
                assert_eq!(params.repository_id.as_ref(), Some(&repository_id));
                assert_eq!(params.glob.as_deref(), Some("badge.*"));
                assert_eq!(params.limit, Some(10));
                let listed = runtime
                    .block_on(server.list_files(Parameters(params)))
                    .expect("list resource files")
                    .0;
                let paths = listed
                    .files
                    .iter()
                    .map(|file| file.path.as_str())
                    .collect::<BTreeSet<_>>();
                assert_eq!(paths, BTreeSet::from([icon, dark]));
            }
        }
    });
}

#[test]
fn kotlin_equality_without_a_link_selects_neither_operand_nor_caller() {
    use crate::mcp::types::{
        ImpactSectionExecution, NavigationTargetSelectionStatus, SearchTextParams,
    };

    let path = "src/main/kotlin/Entry.kt";
    let source = "val current = Any()
val subscription = Any()
fun same() = current == subscription
fun changed() = current!=subscription
class Entry {
    override fun equals(other: Any?) = other === this
    fun distinct(other: Any?) = other!==this
}
fun caller() = same()
";
    with_indexed_files(&[(path, source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        for (line, op) in [(3, "=="), (4, "!="), (6, "==="), (7, "!==")] {
            let hit = runtime
                .block_on(server.search_text(Parameters(SearchTextParams {
                    query: op.into(),
                    glob: Some("Entry.kt".into()),
                    ..Default::default()
                })))
                .expect("operator search")
                .0
                .matches
                .into_iter()
                .find(|hit| hit.line == line)
                .expect("comparison");
            let target = json!({"target":hit.target_ref});
            let cursors = (hit.column..hit.column + op.len())
                .map(|column| json!({"path":path, "line":line, "column":column}));
            for question in std::iter::once(target).chain(cursors) {
                for (tool, answer) in navigation_answers(server, &question) {
                    let selection = &answer["target_selection"];
                    assert_eq!(selection["status"], "unresolved", "{tool} {question}");
                    assert_eq!(selection["symbol_query"], op, "{tool} {question}");
                    assert_eq!(answer["matches"], json!([]), "{tool} {question}");
                }
            }
            let impact = runtime
                .block_on(server.impact_bundle(Parameters(ImpactBundleParams {
                    target: hit.target_ref,
                    ..Default::default()
                })))
                .expect("operator impact")
                .0;
            assert_eq!(impact.symbol, op);
            assert_eq!(
                impact.target_selection.expect("selection").status,
                NavigationTargetSelectionStatus::Unresolved
            );
            assert!(!impact.completeness.complete);
            assert!(impact.incoming_calls.is_empty());
            assert!(impact.sections.iter().all(|section| {
                section.execution == ImpactSectionExecution::NotRunTargetUnresolved
            }));
        }
        let column = column_of(source, 4, "!=");
        for (column, line) in [(column - 1, 1), (column + 2, 2)] {
            let answer = runtime
                .block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                    path: Some(path.into()),
                    line: Some(4),
                    column: Some(column),
                    ..Default::default()
                })))
                .expect("adjacent operand")
                .0;
            assert_eq!(answer.matches[0].line, line);
        }
    });
}

#[test]
fn implicit_kotlin_receivers_do_not_navigate_to_the_enclosing_method() {
    let path = "src/main/kotlin/Part.kt";
    let source = r#"class Part(val id: Int)
fun label(part: Part?) = part?.let { ":${it.id}" }
fun explicit(part: Part) = part.let { it -> it.id }
"#;
    with_indexed_files(&[(path, source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let hits = runtime
            .block_on(
                server.search_text(Parameters(crate::mcp::types::SearchTextParams {
                    query: "it.id".into(),
                    ..Default::default()
                })),
            )
            .expect("implicit and explicit uses")
            .0
            .matches;
        assert_eq!(hits.len(), 2);
        for hit in hits {
            for params in [
                GoToDefinitionParams {
                    target: hit.target_ref,
                    ..Default::default()
                },
                GoToDefinitionParams {
                    path: Some(hit.path),
                    line: Some(hit.line),
                    column: Some(hit.column),
                    ..Default::default()
                },
            ] {
                let answer = runtime
                    .block_on(server.go_to_definition(Parameters(params)))
                    .expect("lambda parameter")
                    .0;
                if hit.line == 2 {
                    assert!(answer.matches.is_empty());
                    assert!(!answer.completeness.complete);
                } else {
                    assert_eq!(answer.matches[0].column, column_of(source, 3, "it ->"));
                }
            }
        }
    });
}

#[test]
fn kotlin_package_extensions_in_unknown_lambdas_are_only_guesses() {
    let actions = "package feed
import lib.Scope
fun Scope.loadFeed(flag: Boolean = false) {}
private fun Scope.onlyMine() {}
fun Scope.repeatIt() {}
fun String.repeatIt() {}
fun Scope.otherFeed() {}
";
    let run = "package feed
import lib.Rule
fun run(rule: Rule) = rule.measure {
    loadFeed()
    onlyMine()
    repeatIt()
    otherFeed()
    rule.loadFeed()
    loadFeed(1, 2)
}
fun noScope() = loadFeed()
";
    let files = [
        ("src/main/kotlin/Actions.kt", actions),
        ("src/main/kotlin/Run.kt", run),
        (
            "src/main/kotlin/Use.kt",
            "package app\nimport feed.loadFeed\nimport lib.Rule\nfun use(rule: Rule) = rule.measure { loadFeed() }\n",
        ),
        (
            "src/main/kotlin/Other.kt",
            "package different\nimport lib.Rule\nfun Rule.otherFeed() {}\nfun other(rule: Rule) = rule.measure { loadFeed() }\n",
        ),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let references = |line, name| {
            let answer = runtime
                .block_on(server.find_references(Parameters(FindReferencesParams {
                    path: Some(files[0].0.into()),
                    line: Some(line),
                    column: Some(column_of(actions, line, name)),
                    include_definition: Some(false),
                    ..Default::default()
                })))
                .expect("extension references")
                .0;
            assert_eq!(answer.mode, NavigationMode::PrecisePartial);
            assert!(!answer.completeness.complete);
            answer
                .matches
                .into_iter()
                .map(|row| (row.path, row.line, row.precision.unwrap_or_default()))
                .collect::<BTreeSet<_>>()
        };
        let local = |line| (files[1].0.to_owned(), line, "heuristic".to_owned());
        assert_eq!(
            references(3, "loadFeed"),
            BTreeSet::from([
                local(4),
                (files[2].0.to_owned(), 2, "precise".to_owned()),
                (files[2].0.to_owned(), 4, "heuristic".to_owned()),
            ])
        );
        assert!(references(4, "onlyMine").is_empty());
        assert!(references(5, "repeatIt").is_empty());
        // A namesake in another package doesn't compete in `feed`.
        assert_eq!(references(7, "otherFeed"), BTreeSet::from([local(7)]));
    });
}

#[test]
fn kotlin_imported_extension_is_only_a_hint_for_an_unknown_receiver() {
    let extension = "package data
import lib.Cursor
fun <T> Cursor.map(block: (Cursor) -> T): List<T> = TODO()
";
    let usage = "package app
import data.map
import lib.Database
interface Mapper { fun map(value: Int): String }
fun read(db: Database, mapper: Mapper) = db.query().use { cursor ->
    cursor.map {
        mapper.map(1)
    }
    cursor.map(1, 2)
}
";
    with_indexed_files(&[("Data.kt", extension), ("Use.kt", usage)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let definition = runtime
            .block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                path: Some("Use.kt".into()),
                line: Some(6),
                column: Some(column_of(usage, 6, ".map") + 1),
                ..Default::default()
            })))
            .expect("unknown cursor type")
            .0;
        assert!(definition.matches.is_empty());
        assert!(!definition.completeness.complete);
        let actions = json!(definition.recovery.next_actions);
        assert_eq!(actions[0]["tool"], "go_to_definition", "{actions}");
        assert_eq!(actions[0]["arguments"]["path"], "Data.kt");
        assert_eq!(actions[0]["arguments"]["line"], 3);
        let callers = runtime
            .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                path: Some("Data.kt".into()),
                line: Some(3),
                column: Some(column_of(extension, 3, "map")),
                ..Default::default()
            })))
            .expect("possible callers")
            .0;
        assert!(!callers.completeness.complete);
        assert_eq!(callers.matches.len(), 1);
        assert_eq!(callers.matches[0].call_line, Some(6));
        assert_eq!(callers.matches[0].precision.as_deref(), Some("heuristic"));
    });
}

#[test]
fn kotlin_member_extension_hint_stays_with_its_owner() {
    let files = [
        (
            "Presenter.kt",
            "package app
import android.content.Intent
class Presenter {
    private fun Array<String>.addresses() {}
    fun read(intent: Intent) = intent.getStringArrayExtra(Intent.EXTRA_EMAIL)?.addresses()
}",
        ),
        (
            "Mail.java",
            "package app; class Mail { void addresses() {} }",
        ),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let answer = runtime
            .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                path: Some(files[0].0.into()),
                line: Some(4),
                column: Some(column_of(files[0].1, 4, "addresses")),
                ..Default::default()
            })))
            .expect("member callers")
            .0;
        assert_eq!(answer.mode, NavigationMode::PrecisePartial);
        assert!(!answer.completeness.complete);
        assert_eq!(answer.matches.len(), 1);
        assert_eq!(answer.matches[0].call_line, Some(5));
        assert_eq!(answer.matches[0].precision.as_deref(), Some("heuristic"));
        let call = runtime
            .block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                path: Some(files[0].0.into()),
                line: Some(5),
                column: Some(column_of(files[0].1, 5, "addresses") + 2),
                ..Default::default()
            })))
            .expect("inspect the unresolved call")
            .0;
        assert!(call.matches.is_empty());
        let actions = json!(call.recovery.next_actions);
        assert_eq!(actions[0]["tool"], "go_to_definition", "{actions}");
        let target = &actions[0]["arguments"];
        assert_eq!(target["path"], files[0].0);
        assert_eq!(target["line"], 4);
        assert_eq!(target["column"], column_of(files[0].1, 4, "addresses"));
    });
}

#[test]
fn kotlin_package_constant_is_a_hint_when_a_base_class_is_missing() {
    let constants = "package app\ninternal const val MARK_READ = \"MARK_READ\"\n";
    let service = "package app
import android.app.Service
class Mail : Service() {
    fun act(action: String) = when (action) {
        MARK_READ -> true
        else -> false
    }
}";
    let files = [
        ("Actions.kt", constants),
        ("Mail.kt", service),
        ("Other.kt", "package other\nconst val MARK_READ = 1\n"),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let usage = column_of(service, 5, "MARK_READ");
        let definition = column_of(constants, 2, "MARK_READ");
        let answer = runtime
            .block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                path: Some("Mail.kt".into()),
                line: Some(5),
                column: Some(usage),
                ..Default::default()
            })))
            .expect("inspect the possible package constant")
            .0;
        assert!(answer.matches.is_empty());
        let actions = json!(answer.recovery.next_actions);
        assert_eq!(actions[0]["tool"], "go_to_definition", "{actions}");
        let target = &actions[0]["arguments"];
        assert_eq!(target["path"], "Actions.kt");
        assert_eq!(target["line"], 2);
        assert_eq!(target["column"], definition);
        let references = runtime
            .block_on(server.find_references(Parameters(FindReferencesParams {
                path: Some("Actions.kt".into()),
                line: Some(2),
                column: Some(definition),
                include_definition: Some(false),
                ..Default::default()
            })))
            .expect("possible constant uses")
            .0;
        assert!(!references.completeness.complete);
        assert_eq!(references.matches.len(), 1);
        let row = &references.matches[0];
        assert_eq!(row.path, "Mail.kt");
        assert_eq!(row.line, 5);
        assert_eq!(row.precision.as_deref(), Some("heuristic"));
    });
}

#[test]
fn kotlin_platform_calls_select_the_actual_without_losing_common_references() {
    let common = "src/commonMain/kotlin/ui/Language.kt";
    let jvm = "src/jvmMain/kotlin/ui/Language.jvm.kt";
    let android = "src/androidMain/kotlin/ui/Language.android.kt";
    let files = [
        (
            common,
            "package ui\nexpect fun applyLanguage()\nfun reset() = applyLanguage()\nfun choose() = applyLanguage()\n",
        ),
        (
            jvm,
            "package ui\nfun update() {\n    applyLanguage()\n}\nactual fun applyLanguage() {}\n",
        ),
        (
            android,
            "package ui\nfun sync() {\n    applyLanguage()\n    applyLanguage()\n}\nactual fun applyLanguage() {}\n",
        ),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let hits = runtime
            .block_on(
                server.search_text(Parameters(crate::mcp::types::SearchTextParams {
                    query: "applyLanguage".into(),
                    ..Default::default()
                })),
            )
            .expect("search calls")
            .0;
        // These two source sets sort on opposite sides of commonMain in the SCIP ids.
        for (path, definition, calls) in [(jvm, 5, 1), (android, 6, 2), (common, 2, 5)] {
            let hit = hits
                .matches
                .iter()
                .find(|m| m.path == path && m.line == 3)
                .expect("call");
            for question in [
                json!({"path": path, "line": hit.line, "column": hit.column}),
                json!({"target": hit.target_ref}),
            ] {
                for (tool, answer) in navigation_answers(server, &question) {
                    let rows = answer["matches"].as_array().expect("matches");
                    match tool {
                        "go_to_definition" | "find_declarations" => {
                            assert_eq!(rows.len(), 1, "{tool} {path}");
                            assert_eq!(rows[0]["path"], path, "{tool} {path}");
                            assert_eq!(rows[0]["line"], definition);
                            assert_eq!(rows[0]["column"], 12);
                        }
                        "find_references" => {
                            let refs = rows.iter().filter(|row| row["match_kind"] == "reference");
                            assert_eq!(refs.count(), calls, "{path}");
                        }
                        "incoming_calls" => assert_eq!(rows.len(), calls, "{path}"),
                        "find_implementations" if path == common => {
                            let paths = rows.iter().map(|row| row["path"].as_str());
                            assert_eq!(paths.collect::<Vec<_>>(), [Some(android), Some(jvm)]);
                        }
                        _ => {}
                    }
                }
            }
        }
    });
}

#[test]
fn kotlin_package_segments_do_not_select_a_same_named_import() {
    let path = "src/main/kotlin/Use.kt";
    let files = [
        ("src/main/kotlin/App.kt", "package lib.app\nval app = 1\n"),
        (path, "import lib.app.app as value\nval result = value\n"),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let hits = runtime
            .block_on(
                server.search_text(Parameters(crate::mcp::types::SearchTextParams {
                    query: "app".into(),
                    glob: Some("Use.kt".into()),
                    ..Default::default()
                })),
            )
            .expect("import")
            .0;
        assert_eq!(hits.matches.len(), 2);
        for hit in hits.matches {
            for question in [
                json!({"target":hit.target_ref}),
                json!({"path":path, "line":1, "column":hit.column}),
            ] {
                let answers = navigation_answers(server, &question);
                if hit.column == 16 {
                    assert_eq!(answers[0].1["matches"][0]["line"], 2);
                } else {
                    for (tool, answer) in answers {
                        assert_eq!(answer["target_selection"]["status"], "unresolved", "{tool}");
                        assert_eq!(answer["matches"], json!([]), "{tool}");
                    }
                }
            }
        }
    });
}

#[test]
fn kotlin_trailing_lambda_calls_exclude_imports_and_function_values() {
    let files = [
        (
            "src/main/kotlin/Theme.kt",
            "package ui\nfun theme(content: () -> Unit) { content() }\n",
        ),
        (
            "src/main/kotlin/App.kt",
            "package app\nimport ui.theme\nfun main() {\n    theme { }\n    val builder = ::theme\n}\n",
        ),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let calls = runtime
            .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                path: Some(files[0].0.to_owned()),
                line: Some(2),
                column: Some(5),
                ..Default::default()
            })))
            .expect("theme callers")
            .0;
        assert_eq!(calls.matches.len(), 1);
        assert_eq!(calls.matches[0].call_line, Some(4));
    });
}

#[test]
fn kotlin_unresolved_calls_do_not_turn_boolean_properties_into_functions() {
    let path = "src/main/kotlin/App.kt";
    let source = "package demo
import vendor.Foreign
class Application : Foreign() {
    companion object {
        var debugFlag: Boolean = false
        val onReady: (Boolean) -> Unit = {}
    }
    override fun setup() {
        getScope().configure {
            debugFlag(true)
            onReady(true)
        }
        debugFlag = false
    }
}
fun read() = Application.debugFlag
";
    with_indexed_files(&[(path, source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        for (line, expected) in [(5, vec![13, 16]), (6, vec![11])] {
            let references = runtime
                .block_on(server.find_references(Parameters(FindReferencesParams {
                    path: Some(path.into()),
                    line: Some(line),
                    column: Some(13),
                    include_definition: Some(false),
                    ..Default::default()
                })))
                .expect("property references")
                .0;
            let mut lines: Vec<_> = references.matches.iter().map(|row| row.line).collect();
            lines.sort_unstable();
            assert_eq!(lines, expected);
        }
    });
}

#[test]
fn kotlin_invoke_callers_exclude_named_arguments_and_value_reads() {
    let path = "src/main/kotlin/Search.kt";
    let source = "class Search { operator fun invoke(query: String) = query }
class Screen(val search: Search) {
    fun run() = search(\"query\")
}
fun create(search: Search) = Screen(search = search)
";
    with_indexed_files(&[(path, source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let calls = runtime
            .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                path: Some(path.into()),
                line: Some(1),
                column: Some(column_of(source, 1, "invoke")),
                ..Default::default()
            })))
            .expect("operator callers")
            .0;
        assert_eq!(calls.matches.len(), 1);
        assert_eq!(calls.matches[0].call_line, Some(3));
        assert_eq!(
            calls.matches[0].call_column,
            Some(column_of(source, 3, "(\""))
        );
    });
}

#[test]
fn kotlin_resolved_operators_are_calls_in_both_directions() {
    let path = "src/main/kotlin/Store.kt";
    let source = "class Store {
    operator fun get(index: Int): Int = 1
    operator fun set(index: Int, value: Int) {}
    operator fun contains(item: Int) = false
}
fun copy(store: Store, array: IntArray) {
    store[1] = store[2]
    array[0] = array[1]
    if (1 in store) return
    val reader = store::get
}
";
    with_indexed_files(&[(path, source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let outgoing = runtime
            .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                path: Some(path.into()),
                line: Some(6),
                column: Some(5),
                ..Default::default()
            })))
            .expect("calls in copy")
            .0;
        assert_eq!(outgoing.matches.len(), 3);
        for (name, declaration, line, token) in [
            ("get", 2, 7, "[2]"),
            ("set", 3, 7, "[1]"),
            ("contains", 4, 9, "in "),
        ] {
            let column = column_of(source, line, token);
            assert!(outgoing.matches.iter().any(|call| {
                call.target_symbol == name
                    && call.call_line == Some(line)
                    && call.call_column == Some(column)
            }));
            let incoming = runtime
                .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                    path: Some(path.into()),
                    line: Some(declaration),
                    column: Some(column_of(source, declaration, name)),
                    ..Default::default()
                })))
                .expect("operator callers")
                .0;
            assert_eq!(incoming.matches.len(), 1);
            assert_eq!(incoming.matches[0].call_line, Some(line));
            assert_eq!(incoming.matches[0].call_column, Some(column));
        }
    });
}

#[test]
fn kotlin_delegate_operators_offer_property_search_without_inventing_calls() {
    let path = "src/main/kotlin/Preferences.kt";
    let source = "import kotlin.properties.ReadWriteProperty
import kotlin.reflect.KProperty
class Preference<T>(val value: T) : ReadWriteProperty<Any?, T> {
    override fun getValue(ref: Any?, property: KProperty<*>): T = value
    override fun setValue(ref: Any?, property: KProperty<*>, value: T) {}
    fun getValue(key: String) = value
}
class Plain {
    fun setValue(ref: Any?, property: KProperty<*>, value: Int) {}
}
fun explicit(pref: Preference<Int>) = pref.getValue(\"key\")
fun local() {
    fun getValue() = 1
    getValue()
}
class Other { operator fun getValue(ref: Any?, property: KProperty<*>) = 1 }
fun direct(other: Other, prop: KProperty<*>) = other.getValue(null, prop)
val count by Other()
";
    let settings = "var enabled: Boolean by Preference(true)\nfun read() = enabled\n";
    let files = [(path, source), ("src/main/kotlin/Settings.kt", settings)];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        for (line, name, pivot, sites) in [
            (4, "getValue", Some("by Preference"), &[][..]),
            (5, "setValue", Some("by Preference"), &[]),
            (6, "getValue", None, &[11]),
            (9, "setValue", None, &[]),
            (13, "getValue", None, &[14]),
            (16, "getValue", Some("by Other"), &[17]),
        ] {
            let question = json!({
                "path": path, "line": line, "column": column_of(source, line, name),
                "include_definition": false,
            });
            let answers = navigation_answers(server, &question);
            let definition = &answers[0].1;
            assert_eq!(definition["mode"], "precise");
            assert_eq!(definition["matches"][0]["line"], line);
            for (tool, answer) in &answers {
                let field = match *tool {
                    "find_references" => "line",
                    "incoming_calls" => "call_line",
                    _ => continue,
                };
                let rows = answer["matches"].as_array().expect("matches");
                let lines = rows.iter().map(|row| row[field].as_u64().expect("site"));
                assert_eq!(lines.collect::<Vec<_>>(), sites, "{tool} {line}");
                assert_eq!(
                    answer["completeness"]["complete"],
                    pivot.is_none(),
                    "{tool} {line}"
                );
                if let Some(query) = pivot {
                    assert_eq!(answer["mode"], "precise_partial");
                    assert_eq!(answer["next_actions"][0]["arguments"]["query"], query);
                    if sites.is_empty() {
                        assert_eq!(answer["zero_hit_reason"], "query_miss");
                    } else {
                        assert_eq!(rows[0]["precision"], "precise");
                    }
                }
            }
            if pivot.is_none() || !sites.is_empty() {
                continue;
            }
            let params = ImpactBundleParams {
                target: serde_json::from_value(definition["matches"][0]["target_ref"].clone())
                    .expect("definition target"),
                ..Default::default()
            };
            let impact = runtime
                .block_on(server.impact_bundle(Parameters(params)))
                .expect("impact")
                .0;
            assert!(!impact.completeness.complete);
            assert_eq!(impact.references_mode, NavigationMode::PrecisePartial);
            assert_eq!(impact.incoming_calls_mode, NavigationMode::PrecisePartial);
            assert!(impact.references.is_empty() && impact.incoming_calls.is_empty());
            let actions = json!(impact.recovery.next_actions);
            assert_eq!(actions[0]["tool"], "search_text");
            let search = serde_json::from_value(actions[0]["arguments"].clone()).expect("search");
            let found = runtime
                .block_on(server.search_text(Parameters(search)))
                .expect("pivot")
                .0;
            assert_eq!(found.matches.len(), 1);
            assert_eq!(found.matches[0].path, files[1].0);
        }
        let property = runtime
            .block_on(server.find_references(Parameters(FindReferencesParams {
                path: Some(files[1].0.into()),
                line: Some(1),
                column: Some(5),
                include_definition: Some(false),
                ..Default::default()
            })))
            .expect("delegated property")
            .0;
        assert!(property.completeness.complete);
        assert_eq!(property.matches.len(), 1);
        assert_eq!(property.matches[0].line, 2);
    });
}

#[test]
fn kotlin_local_functions_own_calls_inside_lambdas_and_replay_as_callers() {
    let path = "Rules.kt";
    let source = "fun check(x: Int) = x > 0
fun decide(x: Int): Boolean {
    fun test(n: Int) = check(n)
    fun parse(n: Int): Boolean {
        return listOf(n).any { test(it) }
    }
    return parse(x) || test(x)
}
";
    with_indexed_files(&[(path, source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let callers = runtime
            .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                path: Some(path.into()),
                line: Some(3),
                column: Some(9),
                ..Default::default()
            })))
            .expect("test callers")
            .0;
        assert_eq!(callers.matches.len(), 2);
        for (site, name, owner, calls) in [(5, "parse", 4, &[5][..]), (7, "decide", 2, &[7, 7][..])]
        {
            let caller = callers
                .matches
                .iter()
                .find(|m| m.call_line == Some(site))
                .expect("caller of local test function");
            assert_eq!((caller.source_symbol.as_str(), caller.line), (name, owner));
            let outgoing = runtime
                .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                    target: caller.target_ref.clone(),
                    ..Default::default()
                })))
                .expect("calls from copied caller")
                .0;
            assert_eq!(
                outgoing
                    .matches
                    .iter()
                    .filter_map(|m| m.call_line)
                    .collect::<Vec<_>>(),
                calls
            );
        }
        let test = runtime
            .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                path: Some(path.into()),
                line: Some(3),
                column: Some(9),
                ..Default::default()
            })))
            .expect("local expression body")
            .0;
        assert_eq!(test.matches.len(), 1);
        assert_eq!(test.matches[0].target_symbol, "check");
    });
}

#[test]
fn kotlin_object_methods_own_their_calls_instead_of_the_factory() {
    let path = "src/main/kotlin/Catalog.kt";
    let source = "interface Query { fun users(): Int }
fun count() = 1
fun open(): Query {
    return object : Query {
        override fun users() = count()
    }
}
";
    with_indexed_files(&[(path, source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let callers = runtime
            .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                path: Some(path.into()),
                line: Some(2),
                column: Some(5),
                ..Default::default()
            })))
            .expect("count callers")
            .0;
        assert_eq!(callers.matches.len(), 1);
        assert_eq!(callers.matches[0].source_symbol, "users");
        assert_eq!(callers.matches[0].line, 5);
        let factory = runtime
            .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                path: Some(path.into()),
                line: Some(3),
                column: Some(5),
                ..Default::default()
            })))
            .expect("factory calls")
            .0;
        assert!(factory.matches.is_empty());
    });
}

#[test]
fn kotlin_class_name_shares_primary_constructor_calls_but_not_type_uses() {
    let path = "src/main/kotlin/Editor.kt";
    let source = concat!(
        "class Session<T>(val accepts: (T) -> Boolean = { true })\n",
        "class Editor {\n",
        "    private var session = Session<Boolean>()\n",
        "    fun startEditing(previous: Session<Boolean>) {\n",
        "        session = Session()\n",
        "        session = Session<Boolean> { it }\n",
        "    }\n",
        "}\n",
    );
    with_indexed_files(&[(path, source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let column = |line| Some(column_of(source, line, "Session"));
        // The type annotation on line 4 selects the class but isn't itself a call.
        for line in [1, 3, 4, 5] {
            let calls = runtime
                .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                    path: Some(path.into()),
                    line: Some(line),
                    column: column(line),
                    ..Default::default()
                })))
                .expect("session callers")
                .0;
            let sites = calls
                .matches
                .iter()
                .map(|hit| (hit.call_line, hit.call_column));
            assert_eq!(
                sites.collect::<Vec<_>>(),
                [3, 5, 6].map(|n| (Some(n), column(n)))
            );
            assert_eq!(calls.matches[1].source_symbol, "startEditing");
        }
        let outgoing = runtime
            .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                path: Some(path.into()),
                line: Some(4),
                column: Some(column_of(source, 4, "startEditing")),
                ..Default::default()
            })))
            .expect("calls in startEditing")
            .0;
        assert_eq!(outgoing.matches.len(), 2);
        for (call, line) in outgoing.matches.iter().zip([5, 6]) {
            assert_eq!(
                (call.call_line, call.call_column),
                (Some(line), column(line))
            );
            assert!(call.target_stable_symbol_id.is_some());
        }
    });
}

#[test]
fn kotlin_outgoing_targets_replay_the_selected_constructor_not_the_class() {
    let path = "src/main/kotlin/Types.kt";
    let types = concat!(
        "annotation class Inject\n",
        "class Ticket @Inject constructor(val id: Int)\n",
        "class Choice {\n",
        "    constructor(n: Int)\n",
        "    constructor(s: String)\n",
        "}\n",
        "class Ready\n",
    );
    let client = "fun makeTickets(t: Ticket) { Ticket(1); Choice(1); Choice(\"x\"); Ready() }\n";
    let files = [(path, types), ("src/test/kotlin/ClientTest.kt", client)];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let search = SearchSymbolParams {
            query: "makeTickets".to_owned(),
            path_class: Some(crate::mcp::types::SearchSymbolPathClass::Support),
            ..Default::default()
        };
        let found = runtime
            .block_on(server.search_symbol(Parameters(search)))
            .expect("caller")
            .0;
        let outgoing = runtime
            .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                target: found.matches[0].target_ref.clone(),
                ..Default::default()
            })))
            .expect("calls in makeTickets")
            .0;
        let incoming = |target| {
            runtime
                .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                    target,
                    ..Default::default()
                })))
                .expect("callers")
                .0
                .matches
        };
        let expected = [
            ("Ticket(1)", 2, "constructor"),
            ("Choice(1)", 4, "constructor"),
            ("Choice(\"x\")", 5, "constructor"),
            ("Ready()", 7, "class"),
        ];
        assert_eq!(outgoing.matches.len(), expected.len());
        for (call, (text, line, kind)) in outgoing.matches.iter().zip(expected) {
            let column = column_of(client, 1, text);
            assert_eq!(call.call_column, Some(column));
            let definition = runtime
                .block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                    target: call.target_ref.clone(),
                    ..Default::default()
                })))
                .expect("follow the outgoing target")
                .0;
            assert_eq!(definition.matches.len(), 1);
            let hit = &definition.matches[0];
            assert_eq!(hit.path, path);
            assert_eq!((hit.line, hit.kind.as_deref()), (line, Some(kind)));
            assert_eq!((call.line, call.column), (hit.line, hit.column));
            if kind == "constructor" {
                assert_eq!(hit.column, column_of(types, line, "constructor"));
                assert!(call.target_stable_symbol_id.is_some());
                assert_eq!(call.target_stable_symbol_id, hit.stable_symbol_id);
            }
            let callers = incoming(call.target_ref.clone());
            assert_eq!(callers.len(), 1);
            assert_eq!(callers[0].call_column, Some(column));
        }
        // The type annotation is a second class reference, not a constructor use.
        let references = |params| {
            runtime
                .block_on(server.find_references(Parameters(FindReferencesParams {
                    include_definition: Some(false),
                    ..params
                })))
                .expect("references")
                .0
                .matches
        };
        let constructor = references(FindReferencesParams {
            target: outgoing.matches[0].target_ref.clone(),
            ..Default::default()
        });
        assert_eq!(constructor.len(), 1);
        assert_eq!(constructor[0].column, column_of(client, 1, "Ticket(1)"));
        let class = references(FindReferencesParams {
            path: Some(path.to_owned()),
            line: Some(2),
            column: Some(7),
            ..Default::default()
        });
        assert_eq!(class.len(), 2);
        assert!(incoming(class[0].target_ref.clone()).is_empty());
    });
}

#[test]
fn an_edit_restores_only_previously_active_indexes_after_losing_frigg() {
    let files = [
        ("main.py", "def run():\n    pass\n"),
        ("one.toy", "type One\n"),
        ("app.lua", "return 1\n"),
    ];
    with_indexed_files(&files, |original| {
        // A fresh server must adopt existing indexes before its first navigation request.
        let root = original.known_workspaces().remove(0).root;
        let config = FriggConfig::from_workspace_roots(vec![root]).expect("workspace config");
        let server = FriggMcpServer::new(config);
        let workspace = server.known_workspaces().remove(0);
        server.adopt_workspace(&workspace, true).expect("adopt");
        assert_eq!(
            server.maybe_spawn_workspace_precise_generation(&workspace, &[], &[]),
            crate::mcp::types::WorkspacePreciseGenerationAction::SkippedNoWork
        );
        let root = &workspace.root;
        let store = root.join(".frigg");
        fs::remove_dir_all(&store).expect("the index directory should be removable");
        let invalidate = server.repository_cache_invalidation_callback();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .expect("test runtime");
        let wait = || {
            assert!(
                runtime.block_on(server.wait_for_repository_precise_generation(
                    &workspace.repository_id,
                    Duration::from_secs(10)
                ))
            );
        };
        // Recreating the database alone reports all files, even without an edit.
        invalidate(
            &workspace.repository_id,
            RepositoryCacheInvalidation::IndexChanged(&["main.py".to_owned()]),
        );
        wait();
        assert!(!store.exists());
        fs::write(root.join("README.md"), "Hello\n").expect("write readme");
        fs::create_dir(root.join("generated.py")).expect("make a directory");
        let other = ["README.md".to_owned(), "generated.py".to_owned()];
        invalidate(
            &workspace.repository_id,
            RepositoryCacheInvalidation::FilesChanged(&other),
        );
        wait();
        assert!(!store.exists(), "no source file changed");
        fs::create_dir_all(store.join("scip")).expect("a new directory");
        fs::write(
            store.join("precise.json"),
            r#"{"precise":{"disabled_generators":["lua"]}}"#,
        )
        .expect("the new config");
        fs::write(
            store.join("scip/other.json"),
            r#"{"documents":[{"relative_path":"one.toy"}]}"#,
        )
        .expect("an index from another tool");
        fs::write(root.join("new.ts"), "export const n = 1;\n").expect("new language");
        fs::write(root.join("main.py"), "\ndef run():\n    pass\n").expect("edited source");
        let changes = ["main.py".to_owned(), "new.ts".to_owned()];
        invalidate(
            &workspace.repository_id,
            RepositoryCacheInvalidation::FilesChanged(&changes),
        );
        wait();
        let indexes = server.usable_scip_files(&workspace).artifact_digests;
        let python = store.join("python/index.scip");
        assert!(indexes.iter().any(|index| index.path == python));
        for other in ["typescript", "toy", "lua"] {
            assert!(!store.join(other).exists(), "unexpected {other} index");
        }
    });
}

#[test]
fn a_queued_edit_restores_the_other_index_without_retrying_a_failed_restore() {
    with_indexed_files(
        &[("one.py", "x = 1\n"), ("two.lua", "return 1\n")],
        |server| {
            let workspace = server.known_workspaces().remove(0);
            let store = workspace.root.join(".frigg");
            assert_eq!(
                server.usable_scip_files(&workspace).artifact_digests.len(),
                2
            );
            let report = server.repository_cache_invalidation_callback();
            let edited = |paths: &[String]| {
                report(
                    &workspace.repository_id,
                    RepositoryCacheInvalidation::FilesChanged(paths),
                );
            };
            // Hold Python until the watcher reports the same edit again, then fail the write.
            let lock = fs::File::options()
                .write(true)
                .open(store.join("python-lock.unfinished"))
                .expect("Python lock");
            lock.lock().expect("hold the writer");
            fs::remove_dir_all(store.join("python")).expect("remove Python index");
            fs::create_dir(store.join("python-index.state.unfinished")).expect("block publication");
            edited(&["one.py".to_owned()]);
            fs::remove_dir_all(store.join("lua")).expect("remove Lua index");
            edited(&["one.py".to_owned(), "two.lua".to_owned()]);
            drop(lock);

            for _ in 0..400 {
                let tasks = server
                    .runtime_state
                    .runtime_task_registry
                    .read()
                    .expect("tasks")
                    .recent_tasks();
                let runs = tasks
                    .iter()
                    .filter(|task| task.kind == RuntimeTaskKind::PreciseGenerate);
                let results = runs.map(|task| task.status).collect::<Vec<_>>();
                if results.len() >= 2 {
                    assert_eq!(
                        results,
                        [RuntimeTaskStatus::Succeeded, RuntimeTaskStatus::Failed]
                    );
                    assert!(store.join("lua/index.sources").is_file());
                    return;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            panic!("the queued Lua restore should finish");
        },
    );
}

#[test]
fn only_a_line_with_several_names_is_ambiguous() {
    let questions = [(1, Some("Reel")), (3, Some("size")), (1, None), (2, None)];
    let questions = questions.map(|(line, text)| ("src/lib.rs", line, text));
    ask_beside_open_names(&questions, |question, tool, answer| {
        if tool == "go_to_definition" {
            let is_ambiguous = question == ("src/lib.rs", 1, None);
            let expected = if is_ambiguous {
                json!(true)
            } else {
                Value::Null
            };
            assert_eq!(answer["ambiguous_location"], expected, "{question:?}");
            assert_eq!(answer["location_warning"].is_string(), is_ambiguous);
            let hint = answer["correction_hint"].as_str().unwrap_or_default();
            assert_eq!(hint.contains("ambiguous"), is_ambiguous, "{hint}");
        }
    });
}

#[test]
fn roc_shorthand_search_hits_keep_both_meanings_until_selected() {
    let source = "module [check]\ndescribe : { name : Str } -> Str\ndescribe = |{ name }| name\ncheck = |name| describe({ name })\n";
    with_indexed_files(&[("src/Client.roc", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let hits = runtime
            .block_on(
                server.search_text(Parameters(crate::mcp::types::SearchTextParams {
                    query: "name".into(),
                    ..Default::default()
                })),
            )
            .expect("search for the field and parameter")
            .0;
        for (line, column) in [(3, 15), (4, 27)] {
            let hit = hits
                .matches
                .iter()
                .find(|m| (m.line, m.column) == (line, column))
                .expect("shorthand hit");
            let answer = runtime
                .block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                    target: hit.target_ref.clone(),
                    ..Default::default()
                })))
                .expect("resolve both shorthand meanings")
                .0;
            assert_eq!(
                answer.matches.iter().map(|m| m.line).collect::<Vec<_>>(),
                [2, line]
            );
            for selected in answer.matches {
                let replay = runtime
                    .block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                        target: selected.target_ref,
                        ..Default::default()
                    })))
                    .expect("follow the selected meaning")
                    .0;
                assert_eq!(replay.matches.len(), 1);
                assert_eq!(replay.matches[0].line, selected.line);
            }
        }
    });
}

#[test]
fn impact_bundle_replays_an_unresolved_record_key_without_selecting_its_function() {
    use crate::mcp::types::{
        ImpactSectionExecution, NavigationResolutionSource, NavigationTargetSelectionStatus,
        NextActionTarget, SearchTextParams,
    };

    // A field named `decode` exists, but nothing ties the argument to that record type.
    let source = "module [batch]\nRow : { decode : U64 }\nbatch = |row|\n    { decode: batch_decode } = row\n    batch_decode\n";
    with_indexed_files(&[("src/Client.roc", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let search = runtime
            .block_on(server.search_text(Parameters(SearchTextParams {
                query: "decode: batch_decode".to_owned(),
                ..Default::default()
            })))
            .expect("find the record key")
            .0;
        let params = search
            .recovery
            .next_actions
            .into_iter()
            .find_map(|action| match action.target {
                NextActionTarget::ImpactBundle(params) => Some(params),
                _ => None,
            })
            .expect("the outline contains the match");
        assert_eq!(params.target, search.matches[0].target_ref);
        let impact = runtime
            .block_on(server.impact_bundle(Parameters(params)))
            .expect("an issued coordinate is valid even if the name is unresolved")
            .0;
        let selection = impact.target_selection.expect("target selection");
        assert_eq!(
            selection.resolution_source,
            NavigationResolutionSource::ResultMatch
        );
        assert_eq!(
            selection.status,
            NavigationTargetSelectionStatus::Unresolved
        );
        assert_eq!(impact.symbol, "decode");
        assert_eq!(
            impact.recovery.error_code.as_deref(),
            Some("UNRESOLVED_NAME")
        );
        assert!(impact.recovery.next_actions.iter().any(|action| matches!(
            &action.target, NextActionTarget::SearchText(params) if params.query == "decode"
        )));
        assert!(impact.symbols.is_empty());
        assert!(impact.proof_targets.is_empty());
        assert!(!impact.completeness.complete);
        assert_eq!(impact.sections.len(), 5);
        assert!(impact.sections.iter().all(|section| {
            section.execution == ImpactSectionExecution::NotRunTargetUnresolved
        }));
    });
}

/// An unresolved field or type must not select the enclosing function.
#[test]
fn an_open_name_is_not_answered_with_the_function_around_it() {
    let questions = [
        ("src/lib.rs", 2, Some("empty")),
        ("src/lib.rs", 3, Some("size")),
        ("src/lib.rs", 3, Some("let")),
        ("src/lib.rs", 3, None),
        ("src/lib.rs", 9, Some("Self")),
        ("src/lib.rs", 21, Some("Self")),
        ("main.goose", 3, Some("Pixel")),
        ("main.goose", 3, Some("fn")),
        ("run.lua", 2, Some("display")),
        ("ui.nim", 3, Some("refresh")),
        ("resources/views/cart.blade.php", 1, Some("x-price.missing")),
        ("resources/views/cart.blade.php", 1, Some("price.missing")),
        ("resources/views/cart.blade.php", 2, Some("refresh")),
        ("resources/views/cart.blade.php", 3, Some("refresh")),
        ("resources/views/cart.blade.php", 4, Some("maxWidth")),
    ];
    ask_beside_open_names(&questions, |question, tool, answer| {
        let selection = &answer["target_selection"];
        match question {
            (
                _,
                _,
                Some(
                    name @ ("empty" | "size" | "Self" | "Pixel" | "price.missing"
                    | "x-price.missing" | "display" | "refresh" | "maxWidth"),
                ),
            ) => {
                let name = name.strip_prefix("x-").unwrap_or(name);
                assert_eq!(answer["mode"], "heuristic_no_precise", "{tool} {name}");
                assert_eq!(answer["matches"], json!([]), "{tool} {name}");
                assert_eq!(selection["status"], "unresolved", "{tool} {name}");
                assert_eq!(selection["symbol_query"], name, "{tool}");
                if name == "display" && matches!(tool, "go_to_definition" | "find_declarations") {
                    let actions = &answer["next_actions"];
                    assert_eq!(actions[0]["tool"], "search_symbol");
                    assert_eq!(actions[0]["arguments"]["query"], name);
                    assert_eq!(actions[1]["tool"], "search_text");
                    assert_eq!(
                        actions[1]["arguments"]["repository_id"],
                        actions[0]["arguments"]["repository_id"]
                    );
                }
            }
            (path, ..) => {
                assert_eq!(selection["status"], "resolved", "{tool} {question:?}");
                let around = match path {
                    "main.goose" => "unused",
                    _ => "run",
                };
                if tool == "go_to_definition" {
                    assert_eq!(answer["matches"][0]["symbol"], around, "{question:?}");
                }
            }
        }
    });
}

#[test]
fn self_means_its_type_and_is_no_reference_to_it() {
    let questions = [
        ("src/lib.rs", 6, Some("Self")),
        ("src/lib.rs", 12, Some("Self")),
        ("src/lib.rs", 16, Some("Self")),
    ];
    ask_beside_open_names(&questions, |(_, line, _), tool, answer| {
        let (name, lines) = match line {
            6 | 16 => ("Reel", vec![1, 5, 8, 15, 20]),
            _ => ("Small", vec![8, 11]),
        };
        let matches = answer["matches"].as_array().expect("matches are a list");
        let found = matches.iter().map(|one| one["line"].as_u64());
        let found = found.collect::<Option<Vec<_>>>();
        match tool {
            "go_to_definition" | "find_declarations" => {
                assert_eq!(matches[0]["symbol"], name, "{tool}");
                assert_eq!(answer["mode"], "precise", "{tool}");
            }
            "find_references" => assert_eq!(found, Some(lines), "{name}"),
            _ => assert_ne!(answer["error_code"], "UNRESOLVED_NAME", "{tool} {name}"),
        }
    });
}

#[test]
fn self_in_a_macro_needs_the_same_type_in_the_expanded_impl() {
    let source = "pub struct Reel; mod other { pub struct Reel; }\n\
                  pub trait Small { fn small() -> Self; }\n\
                  macro_rules! keep { ($($item:item)*) => { $($item)* } }\n\
                  macro_rules! change { (impl Small for $t:tt $body:tt) => { impl Small for (other::Reel, u32) $body } }\n\
                  keep! { impl Small for (Reel, u16) { fn small() -> Self { todo!() } } }\n\
                  change! { impl Small for (Reel, u32) { fn small() -> Self { todo!() } } }\n\
                  unknown! { impl Small for (&str, u16) { fn small() -> Self { todo!() } } }\n\
                  macro_rules! omit { ($item:item) => {} }\n\
                  omit! { impl Small for (u8, u16) { fn small() -> Self { todo!() } } }\n";
    let files = [
        ("Cargo.toml", "[package]\nname = \"demo\"\n"),
        ("src/lib.rs", source),
    ];
    with_indexed_files(&files, |server| {
        for line in [5, 6, 7, 9] {
            let column = column_of(source, line, "Self");
            let question = json!({"path": "src/lib.rs", "line": line, "column": column});
            for (tool, answer) in navigation_answers(server, &question) {
                let message = answer["message"].as_str().expect("an explanation");
                let expected = if line == 5 {
                    "`(Reel, u16)`"
                } else {
                    "cannot tell"
                };
                assert!(message.contains(expected), "{tool} at {line}: {message}");
                assert_eq!(answer["matches"], json!([]), "{tool} at {line}");
                assert_eq!(
                    answer["completeness"]["complete"], false,
                    "{tool} at {line}"
                );
                let next = &answer["next_actions"][0]["arguments"];
                assert_eq!(
                    next["line"].as_u64(),
                    (line == 5).then_some(5),
                    "{tool} at {line}"
                );
            }
        }
    });
}

#[test]
fn self_can_stand_for_a_type_without_a_declaration() {
    let long = format!("({})", vec!["u8"; 5_000].join(", "));
    let types = [
        // Source spelling, normalized display text, and optional linkable type.
        ("&'a Reel", "&'a Reel", Some("Reel")),
        (
            "(String,\n    shapes::Case<T>)",
            "(String, shapes::Case<T>)",
            Some("Case"),
        ),
        ("[u8]", "[u8]", None),
        ("&'a T", "&'a T", None),
        (&long, &format!("{}...", &long[..512]), None),
    ];
    let mut source = "pub mod shapes { pub struct Case<T>(pub T); }\npub struct Reel;\n\
                      pub trait Small { fn small() -> Self; }\n"
        .to_owned();
    let lines = types.map(|(written, ..)| {
        source += &format!("impl<'a, T> Small for {written} {{\nfn small() -> Self {{}}\n}}\n");
        source.lines().count() - 1
    });
    let files = [
        ("Cargo.toml", "[package]\nname = \"demo\"\n"),
        ("src/lib.rs", &source),
    ];
    with_indexed_files(&files, |server| {
        for ((_, named, part), line) in types.into_iter().zip(lines) {
            let question = json!({"path": "src/lib.rs", "line": line, "column": 15});
            for (tool, answer) in navigation_answers(server, &question) {
                let expected = format!(
                    "`Self` stands for the type `{named}` here, which has no declaration of its own."
                );
                assert_eq!(answer["message"], expected, "{tool}");
                assert_eq!(answer["matches"], json!([]), "{tool} {named}");
                assert_eq!(answer["completeness"]["complete"], false, "{tool} {named}");
                assert!(answer.to_string().len() < 10_000, "{tool} {named}");
                let next = &answer["next_actions"][0]["arguments"];
                assert_eq!(next.is_object(), part.is_some(), "{tool} {named}");
                if let Some(part) = part {
                    let (_, found) = navigation_answers(server, next).remove(0);
                    assert_eq!(found["matches"][0]["symbol"], part, "{next}");
                    assert_eq!(found["mode"], "precise", "{next}");
                }
            }
        }
    });
}

/// Tests select full responses by position, so tool order matters.
fn navigation_answers(server: &FriggMcpServer, question: &Value) -> Vec<(&'static str, Value)> {
    let runtime = tokio::runtime::Runtime::new().expect("runtime should start");
    let mut question = question.clone();
    question["response_mode"] = json!("full");
    macro_rules! ask {
        ($($tool:ident),*) => {
            vec![$({
                let params = serde_json::from_value(question.clone()).expect("a question is valid");
                let answer = runtime.block_on(server.$tool(Parameters(params)));
                let answer = answer.expect("there should be an answer").0;
                let answer = serde_json::to_value(answer).expect("an answer is JSON");
                (stringify!($tool), answer)
            }),*]
        };
    }
    ask![
        go_to_definition,
        find_declarations,
        find_references,
        find_implementations,
        incoming_calls,
        outgoing_calls
    ]
}

const WITHOUT_TYPESCRIPT: &str = r#"{"precise": {"disabled_generators": ["typescript"]}}"#;

/// Rust, Go, and Ruby have SCIP coverage. TypeScript has only source outlines.
#[test]
fn a_place_is_not_answered_precisely_from_another_language() {
    let bin_dir = temp_workspace_root("no-generators");
    with_fake_precise_generator_path(&bin_dir, || {
        let workspace_root = temp_workspace_root("navigation-languages");
        let rust = "pub struct Wire;\nimpl Wire {\npub fn word(&self) {}\n\
                pub fn send(&self) { self.word(); flush(); }\n}\npub fn flush() { let tally = 1; drop(tally); }\n";
        let definition = |symbol: &str, line: usize| json!({"symbol": symbol, "range": [line, 5, 9], "symbol_roles": 1});
        let go_index = json!({"documents": [{
            "relative_path": "wire.go",
            "occurrences": [definition("go word().", 1), definition("go read().", 2),
                {"symbol": "local 1", "range": [3, 5, 10], "symbol_roles": 1},
                {"symbol": "local 1", "range": [4, 5, 10]}],
            "symbols": [{"symbol": "go word().", "display_name": "word", "kind": "function"},
                {"symbol": "go read().", "display_name": "read", "kind": "function"},
                {"symbol": "local 1", "display_name": "tally", "kind": "variable"}],
        }, {
            "relative_path": "tool.rb",
            "occurrences": [definition("rb send().", 0), {"symbol": "rb send().", "range": [2, 0, 4]}],
            "symbols": [{"symbol": "rb send().", "display_name": "send", "kind": "method"}],
        }]});
        for (path, contents) in [
            ("Cargo.toml", "[package]\nname = \"demo\"\n"),
            ("src/lib.rs", rust),
            (
                "wire.go",
                "package wire\nfunc word() {}\nfunc read() {\n\tvar tally = 1\n\t_ = tally\n}\n",
            ),
            (".frigg/scip/go.json", &go_index.to_string()),
            (".frigg/precise.json", WITHOUT_TYPESCRIPT),
            (
                "web/wire.ts",
                "export class Wire {\n  word(): void {}\n  read(): void {}\n}\n",
            ),
            (
                "web/host.ts",
                "import { Wire } from './wire';\nexport function run(wire: Wire) {\n  wire.word();\n  \
             wire.read();\n  wire.send();\n}\n",
            ),
            ("tests/flush.ts", "export function flush() {}\n"),
            ("NOTES.txt", "send\n"),
            ("tool.rb", "def  send\nend\nsend\n"),
        ] {
            let path = workspace_root.join(path);
            fs::create_dir_all(path.parent().expect("a file is in a directory"))
                .expect("failed to create a directory");
            fs::write(path, contents).expect("failed to write fixture");
        }
        let server = FriggMcpServer::new(
            FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
                .expect("workspace root must produce valid config"),
        );
        let workspace = server.known_workspaces().remove(0);
        server
            .adopt_workspace(&workspace, true)
            .expect("server should adopt known workspace");
        generate_for_command_line(&server, &workspace.repository_id, &[]);

        let defined_in = |tool: &str, answer: &Value| {
            let rows = answer["matches"].as_array().cloned().unwrap_or_default();
            let is_definition =
                |row: &Value| tool != "find_references" || row["match_kind"] == "definition";
            rows.iter()
                .find(|row| is_definition(row))
                .map(|row| row["path"].clone())
        };
        let place = |path: &str, line: usize, column: usize| json!({"path": path, "line": line, "column": column});
        for (question, file) in [
            // Prefer a TypeScript declaration over indexed namesakes.
            (place("web/host.ts", 3, 8), "web/wire.ts"),
            (place("web/host.ts", 4, 8), "web/wire.ts"),
            (
                json!({"symbol": "word", "path": "web/host.ts"}),
                "web/wire.ts",
            ),
            // A Rust match for a TypeScript use is only a guess.
            (place("web/host.ts", 5, 8), "src/lib.rs"),
            (
                json!({"symbol": "send", "path": "web/host.ts"}),
                "src/lib.rs",
            ),
            (place("NOTES.txt", 1, 1), "src/lib.rs"),
        ] {
            for (tool, answer) in navigation_answers(&server, &question) {
                assert_eq!(answer["mode"], "heuristic_no_precise", "{tool} {question}");
                assert_eq!(
                    answer["completeness"]["complete"], false,
                    "{tool} {question}"
                );
                if !tool.ends_with("calls") && tool != "find_implementations" {
                    assert_eq!(
                        defined_in(tool, &answer),
                        Some(json!(file)),
                        "{tool} {question}"
                    );
                }
            }
        }
        for (question, file) in [
            (place("src/lib.rs", 4, 28), "src/lib.rs"),
            (
                json!({"symbol": "word", "path": "src/lib.rs"}),
                "src/lib.rs",
            ),
            (json!({"symbol": "word", "path": "wire.go"}), "wire.go"),
            (json!({"symbol": "send"}), "src/lib.rs"),
        ] {
            let (tool, answer) = navigation_answers(&server, &question).remove(2);
            assert_eq!(answer["mode"], "precise", "{tool} {question}");
            assert_eq!(
                defined_in(tool, &answer),
                Some(json!(file)),
                "{tool} {question}"
            );
        }

        // External SCIP can cover Ruby without a built-in resolver.
        let (tool, answer) = navigation_answers(&server, &place("tool.rb", 3, 1)).remove(0);
        assert_eq!(answer["mode"], "precise");
        assert_eq!(defined_in(tool, &answer), Some(json!("tool.rb")));

        let runtime = tokio::runtime::Runtime::new().expect("runtime should start");
        // The result handle must retain the TypeScript target despite the indexed Go namesake.
        let found = SearchSymbolParams {
            query: "read".to_owned(),
            path_regex: Some("[.]ts$".to_owned()),
            ..Default::default()
        };
        let found = runtime.block_on(server.search_symbol(Parameters(found)));
        let found = found
            .expect("the method should be found")
            .0
            .matches
            .remove(0);
        for (tool, answer) in navigation_answers(&server, &json!({"target": found.target_ref})) {
            assert_eq!(answer["mode"], "heuristic_no_precise", "{tool} of a result");
        }
        // Without a file hint, a local name can match both languages.
        for (question, files) in [
            (
                json!({"symbol": "tally", "path": "src/lib.rs"}),
                &["src/lib.rs"][..],
            ),
            (json!({"symbol": "tally", "path": "wire.go"}), &["wire.go"]),
            (json!({"symbol": "tally"}), &["src/lib.rs", "wire.go"]),
        ] {
            let params = serde_json::from_value(question.clone()).expect("a question is valid");
            let variables = runtime.block_on(server.find_references(Parameters(params)));
            let variables = variables.expect("the variable should be found").0.matches;
            let found = variables.iter().map(|row| row.path.as_str());
            let found = found.collect::<std::collections::BTreeSet<_>>();
            assert!(found.into_iter().eq(files.iter().copied()), "{question}");
        }
        // The unindexed test namesake limits `flush` coverage even with runtime-only selection.
        for (symbol, mode) in [
            ("flush", NavigationMode::PrecisePartial),
            ("send", NavigationMode::Precise),
        ] {
            let impact = ImpactBundleParams {
                symbol: symbol.to_owned(),
                ..Default::default()
            };
            let impact = runtime.block_on(server.impact_bundle(Parameters(impact)));
            let impact = impact.expect("there should be an answer").0;
            assert_eq!(impact.incoming_calls_mode, mode);
        }

        let _ = fs::remove_dir_all(workspace_root);
    });
}

/// Set the budget to the JVM resolver's exact estimate for the initial fixture.
#[test]
fn a_language_with_too_many_sources_is_left_out_until_there_are_fewer() {
    let workspace_root = temp_workspace_root("too-large")
        .canonicalize()
        .expect("workspace root should canonicalize");
    let bin_dir = temp_workspace_root("too-large-bin");
    let shape = "interface Shape {\n    int area();\n    int edges();\n}\n";
    let circle = "class Circle implements Shape {\n    public int area() { return 3; }\n    \
                  public int edges() { return 0; }\n    int twice(Shape other) { return other.area(); }\n}\n";
    let write = |path: &str, text: &str| {
        let path = workspace_root.join(path);
        fs::create_dir_all(path.parent().expect("a file is in a directory"))
            .expect("failed to create a directory");
        fs::write(path, text).expect("failed to write fixture");
    };
    write("Cargo.toml", "[package]\nname = \"demo\"\n");
    write("src/lib.rs", "pub fn run() {}\npub fn edges() { run() }\n");
    write("Shape.java", shape);
    write("Circle.java", circle);
    let java = crate::languages::resolver_named("jvm").expect("there is a resolver");
    let limit = java.peak_memory(&mut [shape, circle].iter().map(|text| text.len() as u64));
    LOWER_LIMITS
        .lock()
        .expect("no test should panic with the lock")
        .insert(workspace_root.clone(), limit);

    with_fake_precise_generator_path(&bin_dir, || {
        let server = FriggMcpServer::new(
            FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
                .expect("workspace root must produce valid config"),
        );
        let workspace = server.known_workspaces().remove(0);
        server
            .adopt_workspace(&workspace, true)
            .expect("server should adopt known workspace");
        let repository_id = &workspace.repository_id;
        // The registry can evict a completed task before the test reads its ID.
        let last_run = || {
            for _ in 0..400 {
                let registry = server.runtime_state.runtime_task_registry.read();
                let registry = registry.expect("runtime task registry should not be poisoned");
                let kind = RuntimeTaskKind::PreciseGenerate;
                if !registry.has_active_task_for_repository(kind, repository_id) {
                    let mut tasks = registry.recent_tasks().into_iter();
                    return tasks
                        .find(|task| task.kind == kind)
                        .map(|task| task.task_id);
                }
                drop(registry);
                std::thread::sleep(Duration::from_millis(25));
            }
            panic!("the run should have ended");
        };
        let edit = |path: &str, text: Option<&str>| {
            match text {
                Some(text) => write(path, text),
                None => fs::remove_file(workspace_root.join(path)).expect("the file exists"),
            }
            let paths = [path.to_owned()];
            server.repository_cache_invalidation_callback()(
                repository_id,
                RepositoryCacheInvalidation::FilesChanged(&paths),
            );
        };
        let runtime = tokio::runtime::Runtime::new().expect("runtime should start");
        let open = || {
            let params = WorkspaceParams {
                path: Some(workspace_root.display().to_string()),
                resolve_mode: Some(WorkspaceResolveMode::Direct),
                ..WorkspaceParams::default()
            };
            let answer = runtime.block_on(server.workspace(Parameters(params)));
            last_run();
            answer.expect("the workspace should open").0
        };
        let left_out = || {
            let params = Parameters(WorkspaceParams::default());
            let answer = runtime.block_on(server.workspace(params));
            answer.expect("there should be a status").0.precise_left_out
        };
        let index = workspace_root.join(".frigg/jvm/index.scip");
        // Check both a known use of `area` and a conclusive absence of uses for `edges`.
        let use_of_area = column_of(circle, 4, "area");
        let questions = [("Circle.java", 4, use_of_area), ("Shape.java", 3, 9)];
        let questions = questions
            .map(|(path, line, column)| json!({"path": path, "line": line, "column": column}));
        let expect_precise = || {
            assert!(index.is_file());
            for question in &questions {
                for (tool, answer) in navigation_answers(&server, question) {
                    assert_eq!(answer["mode"], "precise", "{tool} {question}: {answer}");
                }
            }
            assert_eq!(left_out(), None);
        };
        let expect_heuristic = || {
            for question in &questions {
                for (tool, answer) in navigation_answers(&server, question) {
                    let context = format!("{tool} {question}: {answer}");
                    assert_eq!(answer["mode"], "heuristic_no_precise", "{context}");
                    assert_eq!(answer["completeness"]["complete"], false, "{context}");
                    assert!(!answer.to_string().contains("Trust this zero"), "{context}");
                    assert!(!answer.to_string().contains("still writing"), "{context}");
                }
            }
            let rust = json!({"path": "src/lib.rs", "line": 2, "column": 20});
            let (_, answer) = navigation_answers(&server, &rust).remove(0);
            assert_eq!(answer["mode"], "precise", "Rust has its index: {answer}");
        };
        let expect_left_out = || {
            expect_heuristic();
            let reason = left_out().expect("the status should say why");
            assert!(reason.starts_with("Frigg makes no precise index of Java and Kotlin here"));
            assert!(reason.contains("`.frigg/scip/`"), "{reason}");
            let summary = server.workspace_precise_summary_for_workspace(&workspace, None);
            let generators = server.workspace_precise_generator_summaries(&workspace);
            let mut generators = generators.into_iter();
            let kotlin = generators.find(|found| found.language.as_deref() == Some("kotlin"));
            let kotlin = kotlin.expect("the generator should be listed");
            assert_eq!(kotlin.state, WorkspacePreciseGeneratorState::Unsupported);
            assert_eq!(kotlin.reason, Some(reason));
            assert_eq!(summary.failure_class, None);
            assert!(!index.exists());
        };

        open();
        expect_precise();

        // At the limit, generation must evict and prewarm only the JVM graph.
        let loaded = || server.cached_precise_graph(repository_id, &workspace_root);
        let before = loaded().expect("the questions loaded it");
        edit("Circle.java", Some(&circle.replace('3', "4")));
        last_run();
        for _ in 0..400 {
            if loaded().is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        let after = loaded().expect("the next version should be loaded");
        let is_kept = |part: usize| Arc::ptr_eq(&before.parts[part], &after.parts[part]);
        assert_eq!([0, 1, 2].map(is_kept), [true, true, false]);
        drop((before, after));
        expect_precise();

        // One extra byte triggers index removal without repeated rebuilds.
        edit("Circle.java", Some(&format!("{circle}\n")));
        expect_heuristic();
        let run = last_run();
        expect_left_out();
        for text in [format!("{circle}\n\n"), format!("{circle}\n\n\n")] {
            edit("Circle.java", Some(&text));
            expect_left_out();
        }
        assert!([None, run].contains(&last_run()));
        // CLI generation and workspace adoption enforce the same limit.
        let changed = ["Circle.java".to_owned()];
        let mut generated = generate_for_command_line(&server, repository_id, &changed).generators;
        let kotlin = generated.remove(0);
        assert!(generated.is_empty());
        let unsupported = crate::mcp::types::WorkspacePreciseGenerationStatus::Unsupported;
        assert_eq!(kotlin.summary.status, unsupported);
        assert!(open().precise_left_out.is_some());
        expect_left_out();

        // The generation budget does not prohibit external coverage.
        let area = |line: usize, column: usize, roles: usize| json!({"symbol": "java area().", "range": [line, column, column + 4], "symbol_roles": roles});
        let other = json!({"documents": [
            {"relative_path": "Shape.java", "occurrences": [area(1, 8, 1)],
                "symbols": [{"symbol": "java area().", "display_name": "area", "kind": "method"}]},
            {"relative_path": "Circle.java", "occurrences": [area(3, use_of_area - 1, 0)]},
        ]});
        write(".frigg/scip/other.json", &other.to_string());
        assert_eq!(left_out(), None);
        let (_, answer) = navigation_answers(&server, &questions[0]).remove(0);
        assert_eq!(answer["mode"], "precise", "{answer}");
        assert_eq!(answer["matches"][0]["path"], "Shape.java");
        fs::remove_file(workspace_root.join(".frigg/scip/other.json"))
            .expect("failed to remove an index");
        expect_left_out();

        // Recompute the estimate after applying generation exclusions.
        let generate = || {
            server.maybe_spawn_workspace_precise_generation(&workspace, &[], &[]);
            last_run();
        };
        generate();
        assert!(!index.exists());
        let excludes = r#"{"precise": {"generation_excludes": ["Circle.java"]}}"#;
        write(".frigg/precise.json", excludes);
        generate();
        assert!(index.is_file());
        assert_eq!(left_out(), None);
        fs::remove_file(workspace_root.join(".frigg/precise.json"))
            .expect("failed to remove the config");

        // Without watcher events, recheck the budget even if the old index remains on disk.
        write("Circle.java", circle);
        assert_eq!(open().precise_left_out, None);
        expect_precise();
        write("Extra.java", "");
        assert_eq!(
            server.usable_scip_files(&workspace).artifact_digests.len(),
            1
        );
        expect_heuristic();
        assert!(index.is_file() && left_out().is_some());
        edit("Extra.java", None);
        last_run();
        expect_precise();

        // Recovery must also respect the memory budget.
        fs::remove_dir_all(workspace_root.join(".frigg/jvm")).expect("remove the index");
        edit("Circle.java", Some(&format!("{circle}\n")));
        last_run();
        expect_left_out();
    });

    LOWER_LIMITS
        .lock()
        .expect("no test should panic with the lock")
        .remove(&workspace_root);
    let _ = fs::remove_dir_all(workspace_root);
    let _ = fs::remove_dir_all(bin_dir);
}

const RUST_OF_PLACES: &str = "pub struct Wire { size: u32, part: u8 }\nimpl Wire {\n\
    pub fn send(&self) { let size = self.size; drop(size) }\n}\npub fn size() { let wire = 1; let drain = wire; drop(drain) }\nmod extra;\n";
const GO_OF_PLACES: &str = "package wire\ntype Wire struct { size int }\n\
    func (w *Wire) Send() { w.size = 1; w.fill() }\n\
    func (w *Wire) fill() { drain(w); print(\"size\"); Println(nil) }\n\
    func Idle() {\n\n}\nfunc size() { w := 1 }\nfunc init() {}\nfunc init() {}\n";

const GO_OUTSIDE_INDEX: &str =
    "package wire\n\nfunc drain(w *Wire) {}\nfunc Println() {}\nfunc Idle() { fill() }\n";

/// One-based byte column of the first match.
fn column_of(source: &str, line: usize, text: &str) -> usize {
    let line = source.lines().nth(line - 1).expect("the line exists");
    line.find(text).expect("the line has this text") + 1
}

/// Mixed coverage: built-in Rust, partial external Go, and unindexed TypeScript.
fn server_with_an_index_of_another_tool(label: &str) -> (PathBuf, FriggMcpServer) {
    let workspace_root = temp_workspace_root(label);
    let occurrence = |line: usize, text: &str, length: usize, symbol: &str, roles: u32| {
        let start = column_of(GO_OF_PLACES, line, text) - 1;
        json!({"symbol": symbol, "range": [line - 1, start, start + length], "symbol_roles": roles})
    };
    let symbol = |symbol: &str, name: &str, kind: &str| json!({"symbol": symbol, "display_name": name, "kind": kind});
    let one_function = |path: &str, name: &str| {
        json!({
            "relative_path": path,
            "occurrences": [{"symbol": name, "range": [1, 5, 9], "symbol_roles": 1}],
            "symbols": [symbol(name, "open", "function")],
        })
    };
    let go_index = json!({"documents": [{
        "relative_path": "wire.go",
        "occurrences": [
            // Some indexes give a module the range of its whole file.
            {"symbol": "go wire/", "range": [0, 0, 7, 22], "symbol_roles": 1},
            occurrence(2, "Wire", 4, "go Wire#", 1),
            occurrence(2, "size", 4, "go Wire#size.", 1),
            occurrence(3, "w *", 1, "local 1", 1),
            occurrence(3, "Send", 4, "go Wire#Send().", 1),
            occurrence(3, "w.size", 1, "local 1", 0),
            occurrence(3, "size", 4, "go Wire#size.", 0),
            occurrence(3, "fill", 4, "go Wire#fill().", 0),
            occurrence(4, "fill", 4, "go Wire#fill().", 1),
            occurrence(4, "Println", 7, "go fmt/Println().", 0),
            occurrence(5, "Idle", 4, "go Idle().", 1),
            occurrence(8, "size", 4, "go size().", 1),
            occurrence(9, "init", 4, "go init().", 1),
            occurrence(10, "init", 4, "go init().", 1),
        ],
        "symbols": [
            symbol("go wire/", "wire", "module"),
            symbol("go Wire#", "Wire", "struct"),
            symbol("go Wire#size.", "size", "field"),
            symbol("local 1", "w", "variable"),
            symbol("go Wire#Send().", "Send", "method"),
            symbol("go Wire#fill().", "fill", "method"),
            symbol("go fmt/Println().", "Println", "function"),
            symbol("go Idle().", "Idle", "function"),
            symbol("go size().", "size", "function"),
            symbol("go init().", "init", "function"),
        ],
    }, one_function("one/open.go", "go one/open()."),
        // Both platform-specific definitions share one SCIP identity.
        one_function("two/open_unix.go", "go two/open()."),
        one_function("two/open_windows.go", "go two/open()."),
    ]});
    for (path, contents) in [
        ("Cargo.toml", "[package]\nname = \"demo\"\n"),
        ("src/lib.rs", RUST_OF_PLACES),
        (
            "src/extra.rs",
            "pub struct Part { wide: u8 }\npub struct Page { wide: u8 }\n",
        ),
        ("wire.go", GO_OF_PLACES),
        ("drain.go", GO_OUTSIDE_INDEX),
        ("one/open.go", "package one\nfunc open() {}\n"),
        ("two/open_unix.go", "package two\nfunc open() {}\n"),
        ("two/open_windows.go", "package two\nfunc open() {}\n"),
        (".frigg/precise.json", WITHOUT_TYPESCRIPT),
        (
            "web/app.ts",
            "class One { draw() {} }\nclass Two { draw() {} }\none.draw();\n",
        ),
        (".frigg/scip/go.json", &go_index.to_string()),
    ] {
        let path = workspace_root.join(path);
        fs::create_dir_all(path.parent().expect("a file is in a directory"))
            .expect("failed to create a directory");
        fs::write(path, contents).expect("failed to write fixture");
    }
    let server = FriggMcpServer::new(
        FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
            .expect("workspace root must produce valid config"),
    );
    let workspace = server.known_workspaces().remove(0);
    server
        .adopt_workspace(&workspace, true)
        .expect("server should adopt known workspace");
    generate_for_command_line(&server, &workspace.repository_id, &[]);
    (workspace_root, server)
}

#[test]
fn a_place_that_no_index_covers_is_answered_from_the_sources() {
    let bin_dir = temp_workspace_root("no-generators");
    with_fake_precise_generator_path(&bin_dir, || {
        let (workspace_root, server) = server_with_an_index_of_another_tool("navigation-uncovered");
        let mut questions = Vec::new();
        for (line, text) in [
            // Keywords, a string literal, and names without an indexed local definition.
            (2, "struct"),
            (3, "func"),
            (4, "drain"),
            (4, "size"),
            (4, "Println"),
            (4, "nil"),
            (6, ""),
        ] {
            let column = column_of(GO_OF_PLACES, line, text);
            questions.push(json!({"path": "wire.go", "line": line, "column": column}));
        }
        // The external index contains these names in `wire.go` but omits `drain.go`.
        for (line, text) in [(3, "Wire"), (5, "Idle"), (5, "fill")] {
            let column = column_of(GO_OUTSIDE_INDEX, line, text);
            questions.push(json!({"path": "drain.go", "line": line, "column": column}));
        }
        questions.push(json!({"symbol": "Idle", "path": "drain.go"}));
        for question in questions {
            for (tool, answer) in navigation_answers(&server, &question) {
                assert_eq!(answer["mode"], "heuristic_no_precise", "{tool} {question}");
                assert_eq!(
                    answer["completeness"]["complete"], false,
                    "{tool} {question}"
                );
            }
        }
        let place =
            json!({"path": "wire.go", "line": 4, "column": column_of(GO_OF_PLACES, 4, "drain")});
        let (_, definition) = navigation_answers(&server, &place).remove(0);
        assert_eq!(definition["matches"][0]["path"], "drain.go");

        let _ = fs::remove_dir_all(workspace_root);
    });
}

#[test]
fn every_navigation_tool_answers_about_the_symbol_at_a_place() {
    let bin_dir = temp_workspace_root("no-generators");
    with_fake_precise_generator_path(&bin_dir, || {
        let (workspace_root, server) = server_with_an_index_of_another_tool("navigation-places");
        // Tools without definition rows expose the target location in selection metadata.
        let about = |tool: &str, answer: &Value| {
            let rows = answer["matches"].as_array().cloned().unwrap_or_default();
            let has_definitions = !tool.ends_with("calls") && tool != "find_implementations";
            let is_definition =
                |row: &&Value| tool != "find_references" || row["match_kind"] == "definition";
            if let Some(row) = rows.iter().find(is_definition).filter(|_| has_definitions) {
                return (row["path"].clone(), row["line"].clone());
            }
            let selection = &answer["metadata"]["target_selection"];
            (
                selection["selected_path"].clone(),
                selection["selected_line"].clone(),
            )
        };
        for (path, source, line, text, defined_at) in [
            // `size` is a field here, not the same-named function.
            ("wire.go", GO_OF_PLACES, 3, "size", 2),
            ("wire.go", GO_OF_PLACES, 2, "size", 2),
            ("wire.go", GO_OF_PLACES, 3, "w.size", 3),
            ("wire.go", GO_OF_PLACES, 3, "fill", 4),
            ("src/lib.rs", RUST_OF_PLACES, 3, "size;", 1),
            ("src/lib.rs", RUST_OF_PLACES, 3, "size =", 3),
        ] {
            let place =
                json!({"path": path, "line": line, "column": column_of(source, line, text)});
            for (tool, answer) in navigation_answers(&server, &place) {
                assert_eq!(
                    about(tool, &answer),
                    (json!(path), json!(defined_at)),
                    "{tool} {place}"
                );
                let has_rows = matches!(
                    tool,
                    "go_to_definition" | "find_declarations" | "find_references"
                );
                if has_rows {
                    assert_eq!(answer["mode"], "precise", "{tool} {place}");
                }
            }
        }

        let place =
            json!({"path": "wire.go", "line": 3, "column": column_of(GO_OF_PLACES, 3, "size")});
        let mut answers = navigation_answers(&server, &place);
        let (_, outgoing) = answers.pop().expect("there are six answers");
        let (_, incoming) = answers.pop().expect("there are six answers");
        // Send assigns to size but only invokes fill.
        assert_eq!(incoming["matches"], json!([]));
        let fill =
            json!({"path": "wire.go", "line": 3, "column": column_of(GO_OF_PLACES, 3, "fill")});
        let calls = navigation_answers(&server, &fill);
        assert_eq!(calls[4].1["matches"][0]["source_symbol"], "Send");
        // A field or variable has no indexed body for outgoing call analysis.
        assert_eq!(outgoing["completeness"]["complete"], false);

        // The edit moves `size` to the stale index position of `Send`.
        let edited = format!("\n{GO_OF_PLACES}");
        fs::write(workspace_root.join("wire.go"), &edited).expect("failed to edit fixture");
        let place = json!({"path": "wire.go", "line": 3, "column": column_of(&edited, 3, "size")});
        for (tool, answer) in navigation_answers(&server, &place) {
            assert_eq!(answer["mode"], "heuristic_no_precise", "{tool} {place}");
        }

        let _ = fs::remove_dir_all(workspace_root);
    });
}

#[test]
fn a_name_beside_a_file_means_one_symbol_or_frigg_asks_back() {
    let bin_dir = temp_workspace_root("no-generators");
    with_fake_precise_generator_path(&bin_dir, || {
        let (workspace_root, server) = server_with_an_index_of_another_tool("navigation-names");
        let about = |answer: &Value| {
            let selection = &answer["metadata"]["target_selection"];
            json!([selection["selected_path"], selection["selected_line"]])
        };
        for (name, path, defined_in, line, uses) in [
            // Prefer exact Rust names over `Wire`, `Part`, or Go's `drain`.
            ("wire", "src/lib.rs", "src/lib.rs", 5, 2),
            ("drain", "src/lib.rs", "src/lib.rs", 5, 2),
            ("part", "src/extra.rs", "src/lib.rs", 1, 1),
            // Exact spelling in another file outranks a case-only match.
            ("wire", "src/extra.rs", "src/lib.rs", 5, 2),
            // Both `init` functions share a SCIP identity.
            ("init", "wire.go", "wire.go", 9, 2),
            // The file hint selects package `two`, not `one`.
            ("open", "two/open_windows.go", "two/open_windows.go", 2, 2),
        ] {
            let question = json!({"symbol": name, "path": path});
            for (tool, answer) in navigation_answers(&server, &question) {
                assert_eq!(
                    about(&answer),
                    json!([defined_in, line]),
                    "{tool} {question}"
                );
                if tool == "find_references" {
                    assert_eq!(answer["mode"], "precise", "{question}");
                    assert_eq!(answer["total_matches"], uses, "{question}");
                    let directory = path.split_once('/').map(|(directory, _)| directory);
                    let rows = answer["matches"].as_array().expect("there are rows").iter();
                    let mut paths = rows.filter_map(|row| row["path"].as_str());
                    assert!(paths.all(|it| it.starts_with(directory.unwrap_or_default())));
                }
            }
        }

        for (path, source, places) in [
            (
                "src/lib.rs",
                RUST_OF_PLACES,
                vec![(1, "size"), (3, "size ="), (5, "size")],
            ),
            ("wire.go", GO_OF_PLACES, vec![(2, "size"), (8, "size")]),
        ] {
            let places = places.into_iter();
            let places = places.map(|(line, text)| (line, column_of(source, line, text)));
            let places = places.collect::<Vec<_>>();
            let question = json!({"symbol": "size", "path": path});
            for (tool, answer) in navigation_answers(&server, &question) {
                let selection = &answer["target_selection"];
                assert_eq!(
                    selection["status"], "disambiguation_required",
                    "{tool} {question}"
                );
                assert_eq!(
                    answer["completeness"]["complete"], false,
                    "{tool} {question}"
                );
                let listed = selection["candidates"]
                    .as_array()
                    .expect("there are candidates");
                if tool == "go_to_definition" {
                    let actions = answer["next_actions"]
                        .as_array()
                        .expect("candidate choices")
                        .iter()
                        .filter(|action| action["tool"] == "go_to_definition")
                        .collect::<Vec<_>>();
                    assert_eq!(actions.len(), listed.len(), "{}", answer["next_actions"]);
                    for (action, candidate) in actions.iter().zip(listed) {
                        for key in ["repository_id", "symbol", "path", "line", "column"] {
                            assert_eq!(action["arguments"][key], candidate[key], "{key}");
                        }
                    }
                }
                let listed = listed.iter().map(|row| json!([row["line"], row["column"]]));
                assert_eq!(
                    listed.collect::<Vec<_>>(),
                    places.iter().map(|it| json!(it)).collect::<Vec<_>>()
                );
            }
            // Retrying a candidate location must work with or without the name.
            for (line, column) in places {
                let question = json!({"path": path, "line": line, "column": column});
                let mut with_name = question.clone();
                with_name["symbol"] = json!("size");
                for (tool, answer) in navigation_answers(&server, &with_name) {
                    let status = &answer["target_selection"]["status"];
                    assert_ne!(status, "disambiguation_required", "{tool} {with_name}");
                }
                for question in [question, with_name] {
                    let (_, definition) = navigation_answers(&server, &question).remove(0);
                    let rows = json!([[
                        definition["matches"][0]["line"],
                        definition["matches"][0]["column"]
                    ]]);
                    assert_eq!(rows, json!([[line, column]]), "{question}");
                    assert_eq!(definition["mode"], "precise", "{question}");
                }
            }
        }

        // A line hint disambiguates the name without selecting the enclosing declaration.
        for (name, path, line, mode) in [
            ("size", "src/lib.rs", 1, "precise"),
            ("size", "src/lib.rs", 5, "precise"),
            ("size", "wire.go", 2, "precise"),
            ("size", "wire.go", 8, "precise"),
            ("draw", "web/app.ts", 1, "heuristic_no_precise"),
            ("draw", "web/app.ts", 2, "heuristic_no_precise"),
        ] {
            let mut question = json!({"symbol": name, "path": path});
            for (tool, answer) in navigation_answers(&server, &question) {
                let status = &answer["target_selection"]["status"];
                assert_eq!(status, "disambiguation_required", "{tool} {question}");
            }
            question["line"] = json!(line);
            for (tool, answer) in navigation_answers(&server, &question) {
                assert_eq!(about(&answer), json!([path, line]), "{tool} {question}");
                if tool == "find_references" {
                    assert_eq!(answer["mode"], mode, "{question}");
                }
            }
        }
        // The module starts at line 1 even though its name appears only in the path.
        let question = json!({"symbol": "extra", "path": "src/extra.rs", "line": 1});
        for (tool, answer) in navigation_answers(&server, &question) {
            assert_eq!(about(&answer), json!(["src/extra.rs", 1]), "{tool}");
        }
        // The exact field name `part` outranks the struct `Part` even without a file hint.
        let question = json!({"symbol": "part"});
        for (tool, answer) in navigation_answers(&server, &question) {
            assert_eq!(about(&answer), json!(["src/lib.rs", 1]), "{tool}");
            if matches!(tool, "go_to_definition" | "find_references") {
                assert_eq!(answer["mode"], "precise", "{tool}");
            }
        }
        // Case-only matches are heuristic and retain the declaration's spelling.
        for (question, real, line) in [
            (json!({"symbol": "PART", "path": "src/lib.rs"}), "part", 1),
            (json!({"symbol": "DRAIN", "path": "src/lib.rs"}), "drain", 5),
            (json!({"symbol": "FILL"}), "fill", 4),
        ] {
            for (tool, answer) in navigation_answers(&server, &question) {
                let selected = &answer["metadata"]["target_selection"]["selected_symbol"];
                assert_eq!(answer["mode"], "heuristic_no_precise", "{tool} {question}");
                assert_eq!(
                    answer["completeness"]["complete"], false,
                    "{tool} {question}"
                );
                assert_eq!(selected, real, "{tool} {question}");
                assert_eq!(about(&answer)[1], line, "{tool} {question}");
            }
        }
        for (question, expected) in [
            (
                json!({"symbol": "SIZE", "path": "src/lib.rs"}),
                json!([["size", 1], ["size", 3], ["size", 5]]),
            ),
            (json!({"symbol": "PART"}), json!([["Part", 1], ["part", 1]])),
            // Distinct structs declare `wide`.
            (json!({"symbol": "wide"}), json!([["wide", 1], ["wide", 2]])),
        ] {
            for (tool, answer) in navigation_answers(&server, &question) {
                let listed = answer["target_selection"]["candidates"].as_array();
                let listed = listed.expect("there are candidates").iter();
                let listed = listed.map(|row| json!([row["symbol"], row["line"]]));
                assert_eq!(
                    json!(listed.collect::<Vec<_>>()),
                    expected,
                    "{tool} {question}"
                );
            }
        }

        // The line overrides a conflicting name, which must be reported to the caller.
        let question = json!({"symbol": "drain", "path": "src/lib.rs", "line": 3});
        let (_, answer) = navigation_answers(&server, &question).remove(2);
        assert_eq!(about(&answer), json!(["src/lib.rs", 3]));
        assert_eq!(answer["mode"], "precise_partial");
        assert_eq!(answer["completeness"]["complete"], false);
        assert_eq!(answer["metadata"]["symbol_not_in_line"], "drain");
        let hint = answer["correction_hint"].as_str().unwrap_or_default();
        assert!(hint.contains("`drain` is not in this line"), "{answer}");
        // Without SCIP, declaration cursors select their own method, while an ambiguous use
        // falls back to the first match. Supplying the name must not change either result.
        for (line, column, defined_in) in [(1, 13, 1), (2, 13, 2), (2, 17, 2), (3, 5, 1)] {
            let place = json!({"path": "web/app.ts", "line": line, "column": column});
            let mut with_name = place.clone();
            with_name["symbol"] = json!("draw");
            for question in [place, with_name] {
                for (tool, answer) in navigation_answers(&server, &question) {
                    let expected = json!(["web/app.ts", defined_in]);
                    assert_eq!(about(&answer), expected, "{tool} {question}");
                }
            }
        }

        let _ = fs::remove_dir_all(workspace_root);
    });
}

const RUST_WITH_NAMES_FROM_OUTSIDE: &str = "use std::collections::HashMap;\npub struct Sender;\n\
    impl Sender { pub fn insert(&self) {} }\npub fn run(map: &mut HashMap<u8, u8>, sender: &Sender) {\n\
    map.insert(1, 2);\nsender.insert();\nmap.insert(3, 4); map.insert(5, 6);\nmap.insert(7, 8); sender.insert();\nmissing().clear(); missing().insert();\n}\n";
const GO_WITH_NAMES_FROM_OUTSIDE: &str = "package wire\ntype Wire struct { Conn }\n\
    func (w *Wire) Send() { w.Write(1); Printf(2); lost(); Println(3) }\nfunc Printf() {}\n";
const BLADE_WITH_NAMES_FROM_OUTSIDE: &str = "{{ route('cart') }}\n{{ $price }}\n";

#[test]
fn a_name_from_outside_is_not_answered_with_a_namesake() {
    let bin_dir = temp_workspace_root("no-generators");
    with_fake_precise_generator_path(&bin_dir, || {
        let workspace_root = temp_workspace_root("navigation-outside");
        // SCIP escapes a space in a package name by doubling it.
        let at = |line: usize, text: &str, length: usize, symbol: &str, roles: u32| {
            let start = column_of(GO_WITH_NAMES_FROM_OUTSIDE, line, text) - 1;
            let symbol = format!("scip-go gomod my  {symbol}");
            json!({"symbol": symbol, "range": [line - 1, start, start + length], "symbol_roles": roles})
        };
        let described = |symbol: &str, name: &str| json!({"symbol": format!("scip-go gomod my  {symbol}"), "display_name": name});
        let go_index = json!({"documents": [{"relative_path": "wire.go", "symbols": [
            described("demo v1 Wire#", "Wire"),
            described("demo v1 Wire#Conn.", "Conn"),
            described("demo v1 Wire#Send().", "Send"),
            described("demo v1 Printf().", "Printf"),
        ], "occurrences": [
            at(2, "Wire", 4, "demo v1 Wire#", 1),
            // An embedded field is declared where its type is named.
            at(2, "Conn", 4, "demo v1 Wire#Conn.", 1),
            at(2, "Conn", 4, "net v1 Conn#", 0),
            at(3, "Send", 4, "demo v1 Wire#Send().", 1),
            at(3, "Write", 5, "net v1 Conn#Write().", 0),
            at(3, "Printf", 6, "fmt v1 Printf().", 0),
            // A missing definition in a partially indexed package need not be external.
            at(3, "lost", 4, "demo v2 lost().", 0),
            // An unindexed file declares `Println` locally.
            at(3, "Println", 7, "more v1 Println().", 0),
            at(4, "Printf", 6, "demo v1 Printf().", 1),
        ]}]});
        for (path, contents) in [
            ("Cargo.toml", "[package]\nname = \"demo\"\n"),
            ("src/lib.rs", RUST_WITH_NAMES_FROM_OUTSIDE),
            ("wire.go", GO_WITH_NAMES_FROM_OUTSIDE),
            ("more/more.go", "package more\nfunc Println() {}\n"),
            (".frigg/scip/go.json", &go_index.to_string()),
            (
                "app.py",
                "import json\n\ndef dumps():\n    pass\n\njson.dumps({})\n",
            ),
            (
                "app.lua",
                "local text = {}\nfunction text.format() end\nstring.format('')\nreturn text\n",
            ),
            ("write.ts", "function Write() {}\nfunction lost() {}\n"),
            (
                "app/Cart.php",
                "<?php\nclass Cart {\n    public $price;\n    function route() {}\n}\n",
            ),
            (
                "resources/views/cart.blade.php",
                BLADE_WITH_NAMES_FROM_OUTSIDE,
            ),
            (
                "stack.blood",
                "fn push() { }\nfn add(mut stack: Vec<u64>) { stack.push(1) }\n",
            ),
        ] {
            let path = workspace_root.join(path);
            fs::create_dir_all(path.parent().expect("a file is in a directory"))
                .expect("failed to create a directory");
            fs::write(path, contents).expect("failed to write fixture");
        }
        let server = FriggMcpServer::new(
            FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
                .expect("workspace root must produce valid config"),
        );
        let workspace = server.known_workspaces().remove(0);
        server
            .adopt_workspace(&workspace, true)
            .expect("server should adopt known workspace");
        generate_for_command_line(&server, &workspace.repository_id, &[]);

        let place = |path: &str, source: &str, line: usize, text: &str| json!({"path": path, "line": line, "column": column_of(source, line, text)});
        let rust = |line, text| place("src/lib.rs", RUST_WITH_NAMES_FROM_OUTSIDE, line, text);
        let go = |line, text| place("wire.go", GO_WITH_NAMES_FROM_OUTSIDE, line, text);
        let blade = |line, text| {
            let path = "resources/views/cart.blade.php";
            place(path, BLADE_WITH_NAMES_FROM_OUTSIDE, line, text)
        };
        // Expected use lines and call count require an identifiable external symbol.
        let inserts = Some((vec![5, 7, 7, 8], 4));
        for (question, name, is_sure, uses) in [
            (rust(1, "HashMap"), "HashMap", true, Some((vec![1, 4], 0))),
            (rust(5, "insert"), "insert", true, inserts.clone()),
            (
                json!({"symbol": "insert", "path": "src/lib.rs", "line": 5}),
                "insert",
                true,
                inserts.clone(),
            ),
            (
                json!({"symbol": "insert", "path": "src/lib.rs", "line": 7}),
                "insert",
                true,
                inserts,
            ),
            (rust(9, "clear"), "clear", true, None),
            (go(3, "Write"), "Write", true, Some((vec![3], 1))),
            (go(3, "Printf"), "Printf", true, Some((vec![3], 1))),
            (blade(1, "route"), "route", true, None),
            // A view component may supply this property to the template.
            (blade(2, "$price"), "$price", false, None),
            (
                json!({"path": "stack.blood", "line": 2, "column": 37}),
                "push",
                true,
                None,
            ),
            (
                json!({"path": "app.py", "line": 6, "column": 6}),
                "dumps",
                true,
                None,
            ),
            // The Lua resolver cannot confirm that this name is external.
            (
                json!({"path": "app.lua", "line": 3, "column": 8}),
                "format",
                false,
                None,
            ),
        ] {
            for (tool, answer) in navigation_answers(&server, &question) {
                let matches = answer["matches"].as_array().expect("matches are a list");
                let lines = matches.iter().map(|one| one["line"].as_u64());
                let lines = lines.collect::<Option<Vec<_>>>();
                match (tool, &uses) {
                    ("find_references", Some((expected, _))) => {
                        assert_eq!(lines.as_ref(), Some(expected), "{question}");
                    }
                    ("incoming_calls", Some((_, expected))) => {
                        assert_eq!(matches.len(), *expected, "{question}");
                        assert!(matches.iter().all(|call| call["relation"] == "calls"));
                    }
                    _ => assert!(matches.is_empty(), "{tool} {question}: {matches:?}"),
                }
                let selection = &answer["target_selection"];
                assert_eq!(
                    selection["status"], "outside_repository",
                    "{tool} {question}"
                );
                assert_eq!(selection["symbol_query"], name, "{tool} {question}");
                assert_eq!(selection["candidate_count"], 0, "{tool} {question}");
                assert_eq!(
                    selection["same_rank_candidate_count"], 0,
                    "{tool} {question}"
                );
                assert!(
                    selection["selected_stable_symbol_id"].is_null(),
                    "{tool} {question}"
                );
                let is_complete = match tool {
                    "go_to_definition" | "find_declarations" => is_sure,
                    // The final `insert` has an unknown receiver, so coverage remains partial.
                    "find_references" | "incoming_calls" => uses.is_some() && name != "insert",
                    _ => false,
                };
                let mode = if is_complete {
                    "precise"
                } else {
                    "precise_partial"
                };
                assert_eq!(answer["mode"], mode, "{tool} {question}");
                assert_eq!(
                    answer["completeness"]["complete"], is_complete,
                    "{tool} {question}"
                );
                // Incomplete answers can report missing index coverage instead.
                if is_complete && matches.is_empty() {
                    assert_eq!(
                        answer["error_code"], "OUTSIDE_REPOSITORY",
                        "{tool} {question}"
                    );
                }
            }
        }

        for (question, file, line, mode) in [
            (rust(6, "insert"), "src/lib.rs", 3, "precise"),
            (
                json!({"symbol": "insert", "path": "src/lib.rs", "line": 8}),
                "src/lib.rs",
                3,
                "precise",
            ),
            (go(2, "Conn"), "wire.go", 2, "precise"),
            (go(4, "Printf"), "wire.go", 4, "precise"),
            (go(3, "Println"), "more/more.go", 2, "heuristic_no_precise"),
            (go(3, "lost"), "write.ts", 2, "heuristic_no_precise"),
        ] {
            let (_, definition) = navigation_answers(&server, &question).remove(0);
            assert_eq!(definition["matches"][0]["path"], file, "{question}");
            assert_eq!(definition["matches"][0]["line"], line, "{question}");
            assert_eq!(definition["mode"], mode, "{question}");
        }

        // External references must not appear as local symbol search results.
        let runtime = tokio::runtime::Runtime::new().expect("runtime should start");
        let found = SearchSymbolParams {
            query: "HashMap".to_owned(),
            ..Default::default()
        };
        let found = runtime.block_on(server.search_symbol(Parameters(found)));
        assert!(
            found
                .expect("there should be an answer")
                .0
                .matches
                .is_empty()
        );

        // The edit moves `Printf` to the stale index position of `Write`.
        let edited = GO_WITH_NAMES_FROM_OUTSIDE.replace("w.Write(1); ", "");
        fs::write(workspace_root.join("wire.go"), &edited).expect("failed to edit fixture");
        for (tool, answer) in navigation_answers(&server, &go(3, "Write")) {
            assert_eq!(answer["mode"], "heuristic_no_precise", "{tool}");
        }

        let _ = fs::remove_dir_all(workspace_root);
    });
}

#[test]
fn python_overload_targets_share_the_body_but_signatures_are_not_calls() {
    let source = "from typing import overload
@overload
def convert(
    value: int,
) -> int: ...
@overload
def convert(value: str) -> str: ...
@overload
def convert(value: float) -> float: ...
def convert(value): return convert(0) if value else value
def run(): return convert('x')
";
    let other = "def convert(value): return value\nconvert(2)\n";
    with_indexed_files(&[("values.py", source), ("other.py", other)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let hits = runtime
            .block_on(server.search_symbol(Parameters(SearchSymbolParams {
                query: "convert".into(),
                path_regex: Some("^values[.]py$".into()),
                path_class: Some(crate::mcp::types::SearchSymbolPathClass::Runtime),
                ..Default::default()
            })))
            .expect("search overloads")
            .0
            .matches;
        assert_eq!(hits.len(), 4);
        let body = hits
            .iter()
            .find(|hit| hit.line == 10)
            .expect("implementation");
        let id = body.stable_symbol_id.as_deref().expect("body identity");
        let direct = json!({"symbol":"convert", "path":"values.py", "line":3, "column":5});
        let targets = hits.iter().map(|hit| json!({"target":hit.target_ref}));
        for question in std::iter::once(direct).chain(targets) {
            for (tool, answer) in navigation_answers(server, &question) {
                let rows = answer["matches"].as_array().expect("matches");
                match tool {
                    "go_to_definition" | "find_declarations" => {
                        assert_eq!(rows.len(), 1);
                        assert_eq!(rows[0]["path"], "values.py");
                        assert_eq!(rows[0]["line"], 10);
                        assert_eq!(rows[0]["column"], 5);
                    }
                    "find_references" => {
                        let refs = rows.iter().filter(|row| row["match_kind"] == "reference");
                        let lines = refs.map(|row| row["line"].as_u64().expect("line"));
                        assert_eq!(lines.collect::<Vec<_>>(), [3, 7, 9, 10, 11]);
                    }
                    "incoming_calls" | "outgoing_calls" => {
                        assert_eq!(answer["target_selection"]["selected_stable_symbol_id"], id);
                        let lines = rows
                            .iter()
                            .map(|row| row["call_line"].as_u64().expect("call"));
                        let expected: &[u64] = if tool == "incoming_calls" {
                            &[10, 11]
                        } else {
                            &[10]
                        };
                        assert_eq!(lines.collect::<Vec<_>>(), expected, "{tool} {question}");
                    }
                    _ => continue,
                }
                assert_eq!(answer["mode"], "precise", "{tool} {question}");
            }
        }
    });
}

#[test]
fn python_calls_without_a_type_count_as_guesses_for_the_only_symbol_with_the_name() {
    let workspace_root = temp_workspace_root("own-python-index");
    let bin_dir = temp_workspace_root("own-python-index-bin");
    fs::create_dir_all(&bin_dir).expect("failed to create fake bin dir");
    for (path, contents) in [
        (
            "cache.py",
            "class Cache:\n    def fetch_mask(self):\n        return 1\n\n\
             class Fast(Cache):\n    def close(self):\n        pass\n\n\
             class Other:\n    def close(self):\n        pass\n    \
             def split(self):\n        pass\n\n\
             def refresh(mask):\n    pass\n\ndef renew(e):\n    refresh(e)\n",
        ),
        (
            "app.py",
            "from cache import Cache\n\ndef run(first, second):\n    first.fetch_mask()\n    \
             second.close()\n    second.split()\n    first.show(fetch_mask=1)\n\n\
             def typed(cache: Cache):\n    cache.fetch_mask()\n",
        ),
        // `tool.py` depends on `cache.py` only through `app.py`.
        (
            "tool.py",
            "from app import run\n\ndef check(value):\n    run(value, value)\n    \
             value.fetch_mask()\n",
        ),
        ("elsewhere.py", "def look(value):\n    value.fetch_mask()\n"),
    ] {
        fs::write(workspace_root.join(path), contents).expect("failed to write fixture");
    }
    with_fake_precise_generator_path(&bin_dir, || {
        let server = FriggMcpServer::new(
            FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
                .expect("workspace root must produce valid config"),
        );
        let workspace = server.known_workspaces().remove(0);
        server
            .adopt_workspace(&workspace, true)
            .expect("server should adopt known workspace");
        generate_for_command_line(&server, &workspace.repository_id, &[]);

        let runtime = tokio::runtime::Runtime::new().expect("runtime should start");
        macro_rules! ask {
            ($tool:ident, $params:ident, $line:expr, $column:expr) => {{
                let params = $params {
                    path: Some("cache.py".to_owned()),
                    line: Some($line),
                    column: Some($column),
                    ..Default::default()
                };
                let response = runtime.block_on(server.$tool(Parameters(params)));
                response.expect("there should be an answer").0
            }};
        }
        let references = |line: usize, column: usize| {
            let response = ask!(find_references, FindReferencesParams, line, column);
            assert_eq!(response.mode, NavigationMode::PrecisePartial);
            assert_eq!(response.total_matches, response.matches.len());
            let places = response.matches.into_iter();
            let places = places.map(|found| {
                let precision = found.precision.unwrap_or_default();
                format!("{}:{} {precision}", found.path, found.line)
            });
            places.collect::<Vec<_>>()
        };
        assert_eq!(
            references(2, 9),
            [
                "app.py:10 precise",
                "cache.py:2 precise",
                "app.py:4 heuristic",
                "tool.py:5 heuristic"
            ]
        );
        // Two classes define `close`, and `split` could also be `str.split`.
        assert_eq!(references(6, 9), ["cache.py:6 precise"]);
        assert_eq!(references(12, 9), ["cache.py:12 precise"]);

        let empty = ask!(incoming_calls, IncomingCallsParams, 6, 9);
        assert_eq!(empty.mode, NavigationMode::PrecisePartial);
        assert!(empty.matches.is_empty());
        let suggestions = json!(empty.recovery.next_actions);
        assert!(
            suggestions
                .as_array()
                .expect("actions")
                .iter()
                .any(|action| {
                    action["tool"] == "search_text"
                        && action["arguments"]["query"] == "Fast.close("
                        && action["arguments"]["repository_id"] == workspace.repository_id
                })
        );

        let callers = ask!(incoming_calls, IncomingCallsParams, 2, 9);
        assert_eq!(callers.mode, NavigationMode::PrecisePartial);
        assert!(callers.recovery.error_code.is_none());
        let refs = ask!(find_references, FindReferencesParams, 2, 9);
        for recovery in [callers.recovery, refs.recovery] {
            let actions = json!(recovery.next_actions);
            let retry = actions
                .as_array()
                .expect("navigation follow-ups")
                .iter()
                .find(|action| action["tool"] == "search_text")
                .expect("check for uses outside the partial graph");
            assert_eq!(retry["arguments"]["query"], "fetch_mask");
            assert_eq!(retry["arguments"]["word"], true);
            assert_eq!(retry["arguments"]["repository_id"], workspace.repository_id);
            assert!(retry["arguments"]["path_regex"].is_null());
        }
        let callers = callers.matches.into_iter();
        let callers = callers.map(|call| (call.source_symbol, call.precision.unwrap_or_default()));
        assert_eq!(
            callers.collect::<Vec<_>>(),
            [
                ("typed", "precise"),
                ("run", "heuristic"),
                ("check", "heuristic")
            ]
            .map(|(name, precision)| (name.to_owned(), precision.to_owned()))
        );

        // The parameter `e` also occurs inside the callee name `refresh`.
        let calls = ask!(outgoing_calls, OutgoingCallsParams, 18, 5).matches;
        let names = calls.into_iter().map(|call| call.target_symbol);
        assert_eq!(names.collect::<Vec<_>>(), ["refresh"]);

        // A parameter annotation is not an implementation.
        let implementations = ask!(find_implementations, FindImplementationsParams, 1, 7).matches;
        let names = implementations.into_iter().map(|found| found.symbol);
        assert_eq!(names.collect::<Vec<_>>(), ["Fast"]);
    });
    let _ = fs::remove_dir_all(workspace_root);
    let _ = fs::remove_dir_all(bin_dir);
}

#[test]
fn php_uses_without_a_type_count_as_guesses_if_they_are_written_like_the_symbol() {
    let workspace_root = temp_workspace_root("own-php-index-guesses");
    let bin_dir = temp_workspace_root("own-php-index-guesses-bin");
    fs::create_dir_all(&bin_dir).expect("failed to create fake bin dir");
    for (path, contents) in [
        (
            "Order.php",
            "<?php\nclass Order {\n    public $total;\n    function ship() {}\n    \
             function total() {}\n    function format() {}\n}\n",
        ),
        (
            "run.php",
            "<?php\nfunction run(Order $order, $größe) {\n    $order->ship();\n    \
             $größe->ship(); $größe->ship;\n    $größe->total;\n    $größe->total();\n    \
             $größe->format();\n}\n",
        ),
    ] {
        fs::write(workspace_root.join(path), contents).expect("failed to write fixture");
    }
    with_fake_precise_generator_path(&bin_dir, || {
        let server = FriggMcpServer::new(
            FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
                .expect("workspace root must produce valid config"),
        );
        let workspace = server.known_workspaces().remove(0);
        server
            .adopt_workspace(&workspace, true)
            .expect("server should adopt known workspace");
        generate_for_command_line(&server, &workspace.repository_id, &[]);

        let runtime = tokio::runtime::Runtime::new().expect("runtime should start");
        let references = |line: usize, column: usize| {
            let params = FindReferencesParams {
                path: Some("Order.php".to_owned()),
                line: Some(line),
                column: Some(column),
                ..Default::default()
            };
            let response = runtime.block_on(server.find_references(Parameters(params)));
            let places = response.expect("there should be an answer").0.matches;
            let places = places.into_iter().map(|found| {
                let precision = found.precision.unwrap_or_default();
                format!("{}:{}:{} {precision}", found.path, found.line, found.column)
            });
            places.collect::<Vec<_>>()
        };
        assert_eq!(
            references(4, 14),
            [
                "Order.php:4:14 precise",
                "run.php:3:13 precise",
                "run.php:4:15 heuristic"
            ]
        );
        // `total` is ambiguous between a property and a method.
        assert_eq!(references(5, 14), ["Order.php:5:14 precise"]);
        // `format` could also be a date method.
        assert_eq!(references(6, 14), ["Order.php:6:14 precise"]);
    });
    let _ = fs::remove_dir_all(workspace_root);
    let _ = fs::remove_dir_all(bin_dir);
}

#[test]
fn an_open_union_arm_does_not_repeat_a_known_trait_call() {
    let source = "<?php
trait Shipping { function shipOrder() {} }
class Order { use Shipping; }
class Pending extends Missing {}
function run(Order|Pending $order, $other) {
    $order->shipOrder(); $order->shipOrder(); $other->shipOrder();
}
";
    with_indexed_files(&[("ship.php", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime should start");
        let search = SearchSymbolParams {
            query: "shipOrder".to_owned(),
            ..Default::default()
        };
        let found = runtime.block_on(server.search_symbol(Parameters(search)));
        let found = found.expect("find the trait method").0;
        let target = found.matches[0].target_ref.clone();
        let references = FindReferencesParams {
            target: target.clone(),
            include_definition: Some(false),
            response_mode: Some(ResponseMode::Full),
            ..Default::default()
        };
        let refs = runtime.block_on(server.find_references(Parameters(references)));
        let refs = refs.expect("find uses of the trait method").0;
        assert_eq!(refs.mode, NavigationMode::PrecisePartial);
        let metadata = refs.metadata.expect("coverage");
        assert_eq!(metadata["open_places_with_this_name"], 3);
        assert!(refs.recovery.next_actions.iter().any(|action| {
            matches!(&action.target, crate::mcp::types::NextActionTarget::SearchText(params) if params.query == "shipOrder")
                && action.reason.contains('3')
        }));
        let expected = [
            (Some(13), Some("precise")),
            (Some(34), Some("precise")),
            (Some(55), Some("heuristic")),
        ];
        assert_eq!(refs.total_matches, expected.len());
        let sites = refs.matches.iter();
        let sites = sites.map(|row| (Some(row.column), row.precision.as_deref()));
        assert_eq!(sites.collect::<Vec<_>>(), expected);

        let mut params = IncomingCallsParams {
            target,
            limit: Some(2),
            ..Default::default()
        };
        for page in expected.chunks(2) {
            let calls = runtime.block_on(server.incoming_calls(Parameters(params.clone())));
            let calls = calls.expect("page through trait calls").0;
            assert_eq!(calls.mode, NavigationMode::PrecisePartial);
            assert_eq!(calls.completeness.total, Some(expected.len()));
            let sites = calls.matches.iter();
            let sites = sites.map(|row| (row.call_column, row.precision.as_deref()));
            assert_eq!(sites.collect::<Vec<_>>(), page);
            params.continuation = calls.completeness.continuation;
        }
        assert!(params.continuation.is_none());
    });
}

#[test]
fn rust_navigation_is_precise_without_rust_analyzer() {
    let workspace_root = temp_workspace_root("own-rust-index");
    let bin_dir = temp_workspace_root("own-rust-index-bin");
    fs::create_dir_all(workspace_root.join("src")).expect("failed to create source fixture");
    fs::create_dir_all(&bin_dir).expect("failed to create fake bin dir");
    // Simulate the rustup shim when the rust-analyzer component is missing.
    write_fake_precise_generator_script_with_body(
        &bin_dir,
        "rust-analyzer",
        "#!/bin/sh\necho \"error: Unknown binary 'rust-analyzer' in official toolchain\" >&2\nexit 1\n",
    );
    for (path, contents) in [
        ("Cargo.toml", "[package]\nname = \"demo\"\n"),
        (
            "src/one.rs",
            "pub struct One;\nimpl One { pub fn apply(&self) {} }\n",
        ),
        (
            "src/two.rs",
            "pub struct Two;\nimpl Two { pub fn apply(&self) {} }\n",
        ),
        (
            "src/lib.rs",
            "mod one;\nmod two;\nuse outside::Thing;\n\
             pub fn run(one: one::One, two: two::Two, thing: Thing) {\n\
             one.apply();\ntwo.apply();\nthing.apply();\n}\n\
             pub struct Shape { size: u8 }\nimpl Shape {\n\
             fn double(&self) -> u8 { self.size + self.size }\n}\n\
             pub fn check(size: u8) {\nassert!(size > 0);\nSome(size).take();\n}\n\
             pub fn shape(size: u8) -> Shape { Shape { size } }\n\
             pub fn width(shape: Shape) -> u8 { let Shape { size } = shape; size }\n",
        ),
        ("tool.py", "def lonely():\n    return 1\n"),
    ] {
        fs::write(workspace_root.join(path), contents).expect("failed to write fixture");
    }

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
        let runtime = tokio::runtime::Runtime::new().expect("runtime should start");
        let definition = |line: usize, column: usize| {
            let params = GoToDefinitionParams {
                path: Some("src/lib.rs".to_owned()),
                line: Some(line),
                column: Some(column),
                ..Default::default()
            };
            let response = runtime
                .block_on(server.go_to_definition(Parameters(params)))
                .expect("a definition should be found")
                .0;
            let places = response.matches.into_iter();
            let places = places.map(|found| (found.path, found.line, found.precision));
            places.collect::<Vec<_>>()
        };
        let declaration = |line: usize, column: usize| {
            let params = FindDeclarationsParams {
                path: Some("src/lib.rs".to_owned()),
                line: Some(line),
                column: Some(column),
                ..Default::default()
            };
            let response = runtime
                .block_on(server.find_declarations(Parameters(params)))
                .expect("a declaration should be found")
                .0;
            let places = response.matches.into_iter();
            let places = places.map(|found| (found.path, found.line, found.precision));
            places.collect::<Vec<_>>()
        };
        let index = workspace_root.join(".frigg/rust/index.sources");
        let made_from = || fs::read_to_string(&index).unwrap_or_default();
        let wait_for_another = |old: &str| {
            for _ in 0..400 {
                let new = made_from();
                if !new.is_empty() && new != old {
                    return new;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            panic!("the index should have been written");
        };

        // Compare retry hints across navigation tools while generation is pending.
        let announcing = |path: &str, line: usize, column: usize| {
            macro_rules! ask {
                ($($tool:ident($params:ident)),*) => {
                    [$({
                        let params = $params {
                            path: Some(path.to_owned()),
                            line: Some(line),
                            column: Some(column),
                            limit: Some(1),
                            response_mode: Some(ResponseMode::Full),
                            ..Default::default()
                        };
                        let response = runtime
                            .block_on(server.$tool(Parameters(params)))
                            .expect("there should be an answer")
                            .0;
                        let answer = serde_json::to_value(&response).expect("an answer is JSON");
                        let reason = &answer["metadata"]["precise_absence_reason"];
                        let is_awaited = reason == "precise_data_is_being_written";
                        assert_eq!(response.recovery.announces_precise_data(), is_awaited);
                        let hint = answer["correction_hint"].as_str().unwrap_or_default();
                        assert_eq!(hint.contains("Repeat the same call"), is_awaited);
                        // A continuation cannot span heuristic and precise result sets.
                        let completeness = response.completeness;
                        let can_continue = completeness.continuation.is_some();
                        assert_eq!(can_continue, completeness.truncated && !is_awaited);
                        (stringify!($tool), is_awaited)
                    }),*]
                };
            }
            let answers = ask![
                go_to_definition(GoToDefinitionParams),
                find_declarations(FindDeclarationsParams),
                find_references(FindReferencesParams),
                find_implementations(FindImplementationsParams),
                incoming_calls(IncomingCallsParams),
                outgoing_calls(OutgoingCallsParams)
            ];
            let answers = answers.into_iter().filter(|(_, is_awaited)| *is_awaited);
            answers.map(|(tool, _)| tool).collect::<Vec<_>>()
        };
        let every_tool = [
            "go_to_definition",
            "find_declarations",
            "find_references",
            "find_implementations",
            "incoming_calls",
            "outgoing_calls",
        ];
        // Hold the writer lock to make the pending state observable.
        let hold_index = || {
            let _ = fs::create_dir(workspace_root.join(".frigg"));
            let path = workspace_root.join(".frigg/rust-lock.unfinished");
            let file = fs::File::create(path).expect("failed to open the lock");
            file.lock().expect("failed to lock");
            file
        };

        // A missing index alone does not justify a retry hint.
        assert!(announcing("src/two.rs", 2, 19).is_empty());
        let held = hold_index();
        server.maybe_spawn_workspace_precise_generation_for_paths(
            &workspace,
            &["Cargo.toml".to_owned()],
            &[],
        );
        // Wait for tool lookup to select the built-in resolver.
        for _ in 0..400 {
            if !announcing("src/two.rs", 2, 19).is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        assert_eq!(announcing("src/two.rs", 2, 19), every_tool);
        assert!(announcing("tool.py", 1, 5).is_empty());
        drop(held);
        let first = wait_for_another("");
        let precise = Some("precise".to_owned());
        assert_eq!(
            definition(5, 6),
            [("src/one.rs".to_owned(), 2, precise.clone())]
        );
        assert!(announcing("src/two.rs", 2, 19).is_empty());
        assert_eq!(
            definition(6, 6),
            [("src/two.rs".to_owned(), 2, precise.clone())]
        );
        // The external receiver cannot identify either local `apply` method.
        let guess = definition(7, 8);
        assert!(guess.iter().all(|(.., precision)| *precision != precise));
        let variable = [("src/lib.rs".to_owned(), 4, precise.clone())];
        assert_eq!(definition(7, 2), variable);
        // The enclosing function does not define external names or operators.
        for (line, column) in [(13, 20), (14, 2), (14, 14), (15, 2), (15, 13)] {
            let guess = definition(line, column);
            assert!(guess.iter().all(|(.., precision)| *precision != precise));
        }
        // Struct shorthand refers to both field and variable. A pattern binds the variable.
        let both = [9, 17].map(|line| ("src/lib.rs".to_owned(), line, precise.clone()));
        assert_eq!(definition(17, 43), both);
        assert_eq!(definition(18, 48), both[..1]);
        assert_eq!(declaration(17, 43), both);
        assert_eq!(declaration(11, 31), both[..1]);
        // Adding the name must preserve both cursor matches.
        let named = json!({"symbol": "size", "path": "src/lib.rs", "line": 17, "column": 43});
        for (tool, answer) in navigation_answers(&server, &named).into_iter().take(2) {
            let rows = answer["matches"].as_array().expect("there are rows").iter();
            let lines = rows.map(|row| row["line"].as_u64()).collect::<Vec<_>>();
            assert_eq!(lines, [Some(9), Some(17)], "{tool}");
        }
        assert_eq!(declaration(7, 2), variable);
        // A cursor on a declaration keyword selects the declared symbol.
        let around = [("src/lib.rs".to_owned(), 13, precise.clone())];
        assert_eq!(definition(13, 6), around);
        assert!(
            !workspace_root
                .join(".frigg/scip")
                .join("rust.scip")
                .exists(),
            "what is in this directory also counts in ranking"
        );

        let references = |path: &str, line: usize, column: usize| {
            let params = FindReferencesParams {
                path: Some(path.to_owned()),
                line: Some(line),
                column: Some(column),
                include_definition: Some(false),
                ..Default::default()
            };
            let response = runtime
                .block_on(server.find_references(Parameters(params)))
                .expect("references should be found")
                .0;
            let places = response.matches.into_iter();
            let places = places.map(|found| (found.path, found.line, found.column));
            (response.mode, places.collect::<Vec<_>>())
        };
        // Keep each method's references separate. The unresolved external call limits
        // coverage but belongs to neither result set.
        let partial = NavigationMode::PrecisePartial;
        let one = (partial, vec![("src/lib.rs".to_owned(), 5, 5)]);
        let two = (partial, vec![("src/lib.rs".to_owned(), 6, 5)]);
        assert_eq!(references("src/two.rs", 2, 19), two);
        assert_eq!(references("src/lib.rs", 5, 6), one);
        // SCIP-only fields and variables must not resolve to enclosing symbols.
        let field = [(11, 31), (11, 43), (17, 43), (18, 48)]
            .map(|(line, column)| ("src/lib.rs".to_owned(), line, column));
        let field = (NavigationMode::Precise, field.to_vec());
        assert_eq!(references("src/lib.rs", 9, 21), field);
        let variable = vec![("src/lib.rs".to_owned(), 6, 1)];
        let variable = (NavigationMode::Precise, variable);
        assert_eq!(references("src/lib.rs", 4, 28), variable);

        let incoming = |path: &str, line: usize, column: usize| {
            let params = IncomingCallsParams {
                path: Some(path.to_owned()),
                line: Some(line),
                column: Some(column),
                ..Default::default()
            };
            let response = runtime.block_on(server.incoming_calls(Parameters(params)));
            let response = response.expect("calls should be found").0;
            let callers = response.matches.into_iter();
            let callers = callers.map(|call| call.source_symbol).collect::<Vec<_>>();
            (response.mode, response.completeness.complete, callers)
        };
        // The unresolved receiver also limits incoming call coverage.
        let run = vec!["run".to_owned()];
        assert_eq!(incoming("src/two.rs", 2, 19), (partial, false, run));
        assert_eq!(
            incoming("src/lib.rs", 13, 8),
            (NavigationMode::Precise, true, Vec::new())
        );
        // A Rust index cannot establish that a Python function has no callers.
        assert_eq!(
            incoming("tool.py", 1, 5),
            (NavigationMode::HeuristicNoPrecise, false, Vec::new())
        );
        let params = IncomingCallsParams {
            path: Some("tool.py".to_owned()),
            line: Some(1),
            column: Some(5),
            ..Default::default()
        };
        let response = runtime.block_on(server.incoming_calls(Parameters(params)));
        let availability = response.expect("there should be an answer").0.availability;
        assert_eq!(
            availability.and_then(|availability| availability.reason),
            Some("no_scip_artifacts_discovered".to_owned())
        );
        let outgoing = |line: usize, column: usize| {
            let params = OutgoingCallsParams {
                path: Some("src/lib.rs".to_owned()),
                line: Some(line),
                column: Some(column),
                ..Default::default()
            };
            let response = runtime.block_on(server.outgoing_calls(Parameters(params)));
            let response = response.expect("calls should be found").0;
            let targets = response.matches.into_iter();
            let targets = targets.map(|call| (call.path, call.line));
            (response.mode, targets.collect::<Vec<_>>())
        };
        let both = ["src/one.rs", "src/two.rs"].map(|path| (path.to_owned(), 2));
        assert_eq!(outgoing(4, 8), (partial, both.to_vec()));

        // The first request after an edit should trigger a rebuild and return a retry hint.
        let held = hold_index();
        fs::write(
            workspace_root.join("src/two.rs"),
            "\n\npub struct Two;\nimpl Two { pub fn apply(&self) {} }\n",
        )
        .expect("failed to edit fixture");
        assert!(!definition(6, 6).is_empty());
        assert_eq!(announcing("src/two.rs", 4, 19), every_tool);
        assert!(announcing("tool.py", 1, 5).is_empty());
        let impact = ImpactBundleParams {
            symbol: "Two".to_owned(),
            ..Default::default()
        };
        let impact = || runtime.block_on(server.impact_bundle(Parameters(impact.clone())));
        let is_awaited = || {
            let impact = impact().expect("there should be an answer").0;
            impact.recovery.announces_precise_data()
        };
        assert!(is_awaited());
        // Field lookup is retryable because the corpus omits fields.
        let field = || {
            let params = GoToDefinitionParams {
                symbol: Some("size".to_owned()),
                ..Default::default()
            };
            let answer = runtime.block_on(server.go_to_definition(Parameters(params)));
            answer.map(|answer| answer.0.matches.len())
        };
        let error = field().expect_err("the field should not be known yet");
        let detail = error.data.expect("the error should have details");
        assert_eq!(detail["error_code"], "resource_not_found");
        assert_eq!(detail["retryable"], true);
        drop(held);
        wait_for_another(&first);
        let own_answer = [("src/two.rs".to_owned(), 4, precise.clone())];
        assert_eq!(definition(6, 6), own_answer);
        assert!(announcing("src/two.rs", 4, 19).is_empty());
        assert!(!is_awaited());
        assert!(field().is_ok_and(|found| found > 0));

        // Use conflicting definitions to test precedence only when external SCIP covers Rust.
        let place_index = |name: &str, extension: &str| {
            let directory = workspace_root.join(".frigg/scip");
            fs::create_dir_all(&directory).expect("failed to create the directory for indexes");
            let symbol = format!("other {extension} demo . One#apply().");
            let index = serde_json::json!({"documents": [
                {"relative_path": format!("src/lib.{extension}"), "occurrences": [
                    {"symbol": symbol, "range": [5, 4, 9]},
                ]},
                {"relative_path": format!("src/one.{extension}"), "occurrences": [
                    {"symbol": symbol, "range": [1, 18, 23], "symbol_roles": 1},
                ], "symbols": [{"symbol": symbol, "display_name": "apply"}]},
            ]});
            fs::write(directory.join(name), index.to_string()).expect("failed to write an index");
        };
        place_index("first.json", "java");
        assert_eq!(definition(6, 6), own_answer);
        place_index("second.json", "rs");
        let other_answer = [("src/one.rs".to_owned(), 2, precise)];
        assert_eq!(definition(6, 6), other_answer);
        fs::remove_file(workspace_root.join(".frigg/scip/second.json"))
            .expect("failed to remove an index");
        assert_eq!(definition(6, 6), own_answer);
        // Protobuf coverage must include Rust even when another language appears first.
        let third = fs::File::create(workspace_root.join(".frigg/scip/third.scip"))
            .expect("failed to create an index");
        let metadata = ScipMetadata {
            tool_name: "other",
            tool_version: "1",
            project_root: "file:///demo",
        };
        let mut third = ScipWriter::new(third, &metadata).expect("metadata should be written");
        let symbol = "other rs demo . One#apply().";
        for (relative_path, range, symbol_roles) in [
            ("src/One.java", ScipRange::on_line(0, 0, 1), 0),
            ("src/lib.rs", ScipRange::on_line(5, 4, 9), 0),
            ("src/one.rs", ScipRange::on_line(1, 18, 23), 1),
        ] {
            let document = ScipDocument {
                language: "",
                relative_path,
                occurrences: &[ScipOccurrence {
                    symbol,
                    range,
                    symbol_roles,
                }],
                symbols: &[ScipSymbol {
                    symbol,
                    display_name: "apply",
                    kind: ScipSymbolKind::Method,
                    relationships: &[],
                }],
            };
            let written = third.write_document(&document);
            written.expect("a document should be written");
        }
        third.finish().expect("the index should be complete");
        assert_eq!(definition(6, 6), other_answer);
    });

    let _ = fs::remove_dir_all(workspace_root);
    let _ = fs::remove_dir_all(bin_dir);
}
