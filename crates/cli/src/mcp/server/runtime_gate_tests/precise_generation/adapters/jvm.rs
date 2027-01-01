//! Selection between `scip-java` for Gradle Kotlin projects and the built-in JVM resolver.

use super::*;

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
    // The shared JVM resolver reports the `kotlin` generator ID even for Java-only sources.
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
