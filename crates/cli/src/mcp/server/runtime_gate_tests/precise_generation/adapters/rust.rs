//! The `rust-analyzer scip` fixture returns the index on stdout, not in a workspace file.

use super::*;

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
