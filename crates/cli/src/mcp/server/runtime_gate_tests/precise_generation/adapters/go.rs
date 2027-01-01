//! The `scip-go` fixture prints progress even in quiet mode. Only the file named by `-o`
//! contains the index.

use super::*;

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
