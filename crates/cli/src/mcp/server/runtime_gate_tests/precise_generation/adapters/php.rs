//! Composer and Laravel tool selection, including the vendor-directory fallback that
//! Frigg patches into a project-local `scip-php` installation.

use super::*;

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
