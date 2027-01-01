//! `scip-python` discovery and publication of a single workspace index in place of stale shards.

use super::*;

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
