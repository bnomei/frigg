#![allow(clippy::panic)]

//! Manifest identity, incremental projection repair and branch snapshot reuse tests.

use super::support::*;

#[test]
fn manifest_diff_classifies_added_modified_deleted_in_path_order() {
    let old = vec![
        digest("repo/zeta.rs", 10, Some(10), "hash-z"),
        digest("repo/alpha.rs", 1, Some(1), "hash-a"),
        digest("repo/charlie.rs", 3, Some(3), "hash-c-old"),
    ];
    let new = vec![
        digest("repo/bravo.rs", 2, Some(2), "hash-b"),
        digest("repo/charlie.rs", 4, Some(4), "hash-c-new"),
        digest("repo/zeta.rs", 10, Some(10), "hash-z"),
    ];

    let manifest_diff = diff(&old, &new);

    assert_eq!(
        manifest_diff.added,
        vec![digest("repo/bravo.rs", 2, Some(2), "hash-b")]
    );
    assert_eq!(
        manifest_diff.modified,
        vec![digest("repo/charlie.rs", 4, Some(4), "hash-c-new")]
    );
    assert_eq!(
        manifest_diff.deleted,
        vec![digest("repo/alpha.rs", 1, Some(1), "hash-a")]
    );
}

#[cfg(unix)]
#[test]
fn changed_only_retains_previous_entry_when_digest_read_fails() -> FriggResult<()> {
    let root = temp_workspace_root("manifest-changed-only-read-failure-retains-entry");
    prepare_workspace(&root, &[("src/lib.rs", "pub fn original() {}\n")])?;

    let builder = ManifestBuilder::default();
    let previous = builder.build(&root)?;
    let file_path = root.join("src/lib.rs");
    let previous_entry = previous
        .iter()
        .find(|entry| entry.path == file_path)
        .cloned()
        .expect("previous manifest should contain the seeded file");

    fs::write(&file_path, "pub fn modified_with_a_longer_body() {}\n").map_err(FriggError::Io)?;
    set_file_mode(&file_path, 0o000)?;

    let output = builder.build_changed_only_with_diagnostics(&root, &previous, Some(5))?;

    set_file_mode(&file_path, 0o644)?;

    assert!(
        output
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.kind == ManifestDiagnosticKind::Read
                && diagnostic.path.as_deref() == Some(file_path.as_path())),
        "a Read diagnostic should be recorded for the unreadable file"
    );
    let retained = output
        .entries
        .iter()
        .find(|entry| entry.path == file_path)
        .expect("file with a transient read failure must be retained, not dropped");
    assert_eq!(
        retained, &previous_entry,
        "retained entry should reuse the previous digest verbatim"
    );
    assert!(
        diff(&previous, &output.entries).deleted.is_empty(),
        "a still-present file must not be classified as deleted after a read failure"
    );
    assert_eq!(
        output.files_checked_at_ns,
        Some(5),
        "the retained digest is no newer than before"
    );

    cleanup_workspace(&root);
    Ok(())
}

#[cfg(unix)]
#[test]
fn changed_only_fails_when_hinted_existing_file_digest_read_fails() -> FriggResult<()> {
    let root = temp_workspace_root("manifest-changed-only-hinted-read-failure-errors");
    prepare_workspace(&root, &[("src/lib.rs", "pub fn original() {}\n")])?;

    let builder = ManifestBuilder::default();
    let previous = builder.build(&root)?;
    let file_path = root.join("src/lib.rs");

    fs::write(&file_path, "pub fn modified_with_a_longer_body() {}\n").map_err(FriggError::Io)?;
    set_file_mode(&file_path, 0o000)?;

    let err = builder
        .build_changed_only_with_hints_and_diagnostics(
            &root,
            &previous,
            None,
            &[PathBuf::from("src/lib.rs")],
        )
        .expect_err("hinted unreadable files must fail instead of reusing stale digests");

    set_file_mode(&file_path, 0o644)?;

    assert!(
        matches!(err, FriggError::Io(_)),
        "expected hinted unreadable file to surface as an IO error, got {err:?}"
    );

    cleanup_workspace(&root);
    Ok(())
}

#[cfg(unix)]
#[test]
fn changed_only_leaves_out_new_files_that_cannot_be_read() -> FriggResult<()> {
    let root = temp_workspace_root("manifest-changed-only-new-read-failure");
    prepare_workspace(&root, &[("src/lib.rs", "pub fn original() {}\n")])?;

    let builder = ManifestBuilder::default();
    let previous = builder.build(&root)?;
    prepare_workspace(
        &root,
        &[
            ("src/a.rs", "pub fn a() {}\n"),
            ("src/b.rs", "pub fn b() {}\n"),
            ("src/c.rs", "pub fn c() {}\n"),
        ],
    )?;
    let unreadable = [root.join("src/a.rs"), root.join("src/c.rs")];
    for file in &unreadable {
        set_file_mode(file, 0o000)?;
    }

    let full = builder.build_with_diagnostics(&root)?;
    for hints in [&[][..], &unreadable] {
        let changed =
            builder.build_changed_only_with_hints_and_diagnostics(&root, &previous, None, hints)?;
        let paths = changed.entries.iter().map(|entry| entry.path.clone());
        assert_eq!(
            paths.collect::<Vec<_>>(),
            [root.join("src/b.rs"), root.join("src/lib.rs")]
        );
        assert_eq!(changed.entries, full.entries);
        assert_eq!(changed.diagnostics.len(), 2);
        assert_eq!(changed.diagnostics, full.diagnostics);
    }

    set_file_mode(&unreadable[0], 0o644)?;
    let changed = builder.build_changed_only_with_diagnostics(&root, &full.entries, None)?;
    assert!(
        changed
            .entries
            .iter()
            .any(|entry| entry.path == unreadable[0])
    );

    cleanup_workspace(&root);
    Ok(())
}

#[test]
fn changed_only_directory_hint_rehashes_child_with_matching_metadata() -> FriggResult<()> {
    let root = temp_workspace_root("manifest-changed-only-directory-hint");
    prepare_workspace(&root, &[("src/lib.rs", "pub fn original() {}\n")])?;

    let builder = ManifestBuilder::default();
    let original = builder.build(&root)?;
    let original_entry = original
        .iter()
        .find(|entry| entry.path == root.join("src/lib.rs"))
        .cloned()
        .expect("original manifest should contain src/lib.rs");

    fs::write(root.join("src/lib.rs"), "pub fn changed() {}\n").map_err(FriggError::Io)?;
    let current = builder.build(&root)?;
    let current_entry = current
        .iter()
        .find(|entry| entry.path == root.join("src/lib.rs"))
        .cloned()
        .expect("current manifest should contain src/lib.rs");
    let stale_metadata_entry = FileDigest {
        hash_blake3_hex: original_entry.hash_blake3_hex.clone(),
        ..current_entry.clone()
    };

    let edited_at_ns = current_entry.mtime_ns.expect("the file should have a time");
    let next_second_ns = edited_at_ns + 1_000_000_000;
    let next_minute_ns = edited_at_ns + 60_000_000_000;
    let unchanged_without_hint = builder.build_changed_only_with_hints_and_diagnostics(
        &root,
        std::slice::from_ref(&stale_metadata_entry),
        Some(next_minute_ns),
        &[],
    )?;
    assert_eq!(
        unchanged_without_hint
            .entries
            .first()
            .map(|entry| entry.hash_blake3_hex.as_str()),
        Some(original_entry.hash_blake3_hex.as_str()),
        "matching metadata without a dirty hint should reuse the previous digest"
    );
    assert_eq!(
        unchanged_without_hint.files_checked_at_ns,
        Some(next_minute_ns)
    );
    // Neither a check within the clock tolerance nor a missing check time permits hash reuse.
    for checked_at_ns in [Some(next_second_ns), None] {
        let checked = builder.build_changed_only_with_diagnostics(
            &root,
            std::slice::from_ref(&stale_metadata_entry),
            checked_at_ns,
        )?;
        assert_eq!(checked.entries.first(), Some(&current_entry));
        assert!(checked.files_checked_at_ns >= Some(edited_at_ns));
    }

    let changed_with_directory_hint = builder.build_changed_only_with_hints_and_diagnostics(
        &root,
        &[unchanged_without_hint.entries[0].clone()],
        Some(next_minute_ns),
        &[PathBuf::from("src")],
    )?;
    assert_eq!(
        changed_with_directory_hint
            .entries
            .first()
            .map(|entry| entry.hash_blake3_hex.as_str()),
        Some(current_entry.hash_blake3_hex.as_str()),
        "a dirty directory hint should force child files to be rehashed"
    );

    cleanup_workspace(&root);
    Ok(())
}

#[test]
fn navigation_symbol_target_rank_is_stable_and_precedence_ordered() {
    let symbol = SymbolDefinition {
        stable_id: blake3::Hash::from_bytes([0xa7; 32]).into(),
        language: SymbolLanguage::Rust,
        kind: SymbolKind::Struct,
        name: "User".to_owned(),
        path: Path::new("src/lib.rs").into(),
        line: 1,
        span: SourceSpan {
            start_byte: 0,
            end_byte: 10,
            start_line: 1,
            start_column: 1,
            end_line: 1,
            end_column: 10,
        },
    };

    let id = format!("sym-{}", "a7".repeat(32));
    assert_eq!(symbol.stable_id.to_string(), id);
    assert_eq!(navigation_symbol_target_rank(&symbol, &id), Some(0));
    for other in [
        &id[4..],
        &id[..67],
        &id.to_uppercase(),
        &id.replace('a', "A"),
    ] {
        assert_eq!(
            navigation_symbol_target_rank(&symbol, other),
            None,
            "{other}"
        );
    }
    assert_eq!(navigation_symbol_target_rank(&symbol, "User"), Some(1));
    assert_eq!(navigation_symbol_target_rank(&symbol, "user"), Some(2));
    assert_eq!(navigation_symbol_target_rank(&symbol, "Account"), None);
}

#[test]
fn manifest_diff_detects_mtime_only_change_as_modified() {
    let old = vec![digest("repo/file.rs", 10, Some(100), "same-hash")];
    let new = vec![digest("repo/file.rs", 10, Some(200), "same-hash")];

    let manifest_diff = diff(&old, &new);

    assert!(manifest_diff.added.is_empty());
    assert_eq!(
        manifest_diff.modified,
        vec![digest("repo/file.rs", 10, Some(200), "same-hash")]
    );
    assert!(manifest_diff.deleted.is_empty());
}

#[test]
fn manifest_diff_is_empty_for_identical_records_with_different_input_order() {
    let old = vec![
        digest("repo/b.rs", 2, Some(2), "hash-b"),
        digest("repo/a.rs", 1, Some(1), "hash-a"),
        digest("repo/c.rs", 3, Some(3), "hash-c"),
    ];
    let new = vec![
        digest("repo/c.rs", 3, Some(3), "hash-c"),
        digest("repo/a.rs", 1, Some(1), "hash-a"),
        digest("repo/b.rs", 2, Some(2), "hash-b"),
    ];

    let manifest_diff = diff(&old, &new);

    assert!(manifest_diff.added.is_empty());
    assert!(manifest_diff.modified.is_empty());
    assert!(manifest_diff.deleted.is_empty());
}

#[test]
fn determinism_manifest_builder_repeated_runs_match_exactly() -> FriggResult<()> {
    let fixture_root = prepare_manifest_fixture_workspace("manifest-builder-determinism-runs")?;
    let builder = ManifestBuilder::default();

    let first = builder.build(&fixture_root)?;
    let second = builder.build(&fixture_root)?;
    let third = builder.build(&fixture_root)?;

    assert_eq!(first, second);
    assert_eq!(second, third);
    cleanup_workspace(&fixture_root);
    Ok(())
}

#[test]
fn determinism_manifest_builder_uses_fixture_only_expected_paths() -> FriggResult<()> {
    let fixture_root = prepare_manifest_fixture_workspace("manifest-builder-determinism-paths")?;
    let builder = ManifestBuilder::default();

    let manifest = builder.build(&fixture_root)?;
    let relative_paths = manifest_relative_paths(&manifest, &fixture_root)?;

    assert_eq!(
        relative_paths,
        vec![
            PathBuf::from("README.md"),
            PathBuf::from("src/lib.rs"),
            PathBuf::from("src/nested/data.txt"),
        ]
    );
    cleanup_workspace(&fixture_root);
    Ok(())
}

#[test]
fn manifest_builder_respects_gitignored_contract_artifacts() -> FriggResult<()> {
    let workspace_root = temp_workspace_root("manifest-builder-gitignored-contracts");
    prepare_workspace(
        &workspace_root,
        &[
            ("contracts/errors.md", "invalid_params\n"),
            ("src/main.rs", "fn main() {}\n"),
        ],
    )?;
    fs::write(workspace_root.join(".gitignore"), "contracts\n").map_err(FriggError::Io)?;

    let manifest = ManifestBuilder::default().build(&workspace_root)?;
    let relative_paths = manifest_relative_paths(&manifest, &workspace_root)?;

    assert!(
        !relative_paths.contains(&PathBuf::from("contracts/errors.md")),
        "manifest discovery should respect gitignored contract artifacts"
    );

    Ok(())
}

#[test]
fn nested_checkout_uses_its_own_excludes() -> FriggResult<()> {
    let parent = temp_workspace_root("nested-ignores");
    prepare_workspace(&parent, &[(".git/info/exclude", "public.txt\n")])?;
    let child = parent.join("child");
    prepare_workspace(
        &child,
        &[
            (".git/info/exclude", "private.txt\n"),
            ("src/public.txt", "public"),
            ("src/private.txt", "private"),
        ],
    )?;
    let manifest = ManifestBuilder::default().build(&child)?;
    assert_eq!(
        manifest_relative_paths(&manifest, &child)?,
        [PathBuf::from("src/public.txt")]
    );
    cleanup_workspace(&parent);
    Ok(())
}

#[test]
fn manifest_builder_excludes_target_artifacts_without_gitignore() -> FriggResult<()> {
    let workspace_root = temp_workspace_root("manifest-builder-target-exclusion");
    prepare_workspace(
        &workspace_root,
        &[
            ("src/main.rs", "fn main() {}\n"),
            ("target/debug/app", "binary\n"),
        ],
    )?;

    let manifest = ManifestBuilder::default().build(&workspace_root)?;
    let relative_paths = manifest_relative_paths(&manifest, &workspace_root)?;

    assert!(
        !relative_paths
            .iter()
            .any(|path| path.starts_with(Path::new("target"))),
        "target artifacts must stay excluded from manifest discovery: {relative_paths:?}"
    );

    Ok(())
}

#[test]
fn manifest_builder_respects_root_ignore_file_for_auxiliary_trees() -> FriggResult<()> {
    let workspace_root = temp_workspace_root("manifest-builder-root-ignore");
    prepare_workspace(
        &workspace_root,
        &[
            ("src/main.rs", "fn main() {}\n"),
            ("auxiliary/embedded-repo/src/lib.rs", "pub fn leaked() {}\n"),
        ],
    )?;
    fs::write(workspace_root.join(".ignore"), "auxiliary/\n").map_err(FriggError::Io)?;

    let manifest = ManifestBuilder::default().build(&workspace_root)?;
    let relative_paths = manifest_relative_paths(&manifest, &workspace_root)?;

    assert!(
        !relative_paths
            .iter()
            .any(|path| path.starts_with(Path::new("auxiliary"))),
        "root ignore files must exclude auxiliary trees from manifest discovery: {relative_paths:?}"
    );

    Ok(())
}

#[test]
fn incremental_roundtrip_persist_load_and_diff() -> FriggResult<()> {
    let db_path = temp_db_path("incremental-roundtrip");
    let fixture_root = prepare_manifest_fixture_workspace("manifest-builder-roundtrip")?;
    let manifest_store = ManifestStore::new(&db_path);
    manifest_store.initialize()?;

    let repository_id = "repo-001";
    let snapshot_old = "snapshot-001";
    let snapshot_new = "snapshot-002";
    let builder = ManifestBuilder::default();
    let old_manifest = builder.build(&fixture_root)?;

    manifest_store.persist_snapshot_manifest(repository_id, snapshot_old, &old_manifest)?;
    let loaded_old = manifest_store.load_snapshot_manifest(snapshot_old)?;
    assert_eq!(loaded_old.as_ref(), Some(&old_manifest));

    let latest_before = manifest_store
        .load_latest_manifest_for_repository(repository_id)?
        .expect("expected latest repository manifest");
    assert_eq!(latest_before.snapshot_id, snapshot_old);
    assert_eq!(latest_before.entries, old_manifest);

    let new_manifest = mutate_manifest_for_incremental_roundtrip(&old_manifest, &fixture_root)?;
    manifest_store.persist_snapshot_manifest(repository_id, snapshot_new, &new_manifest)?;

    let loaded_new = manifest_store.load_snapshot_manifest(snapshot_new)?;
    assert_eq!(loaded_new.as_ref(), Some(&new_manifest));

    let latest_after = manifest_store
        .load_latest_manifest_for_repository(repository_id)?
        .expect("expected latest repository manifest after second snapshot");
    assert_eq!(latest_after.snapshot_id, snapshot_new);
    assert_eq!(latest_after.entries, new_manifest);

    let manifest_diff = diff(&latest_before.entries, &latest_after.entries);
    assert_eq!(manifest_diff.added.len(), 1);
    assert_eq!(manifest_diff.modified.len(), 1);
    assert_eq!(manifest_diff.deleted.len(), 1);
    assert_eq!(
        manifest_diff.added[0].path,
        fixture_root.join("src/incremental-new.rs")
    );
    assert_eq!(
        manifest_diff.modified[0].path,
        fixture_root.join("README.md")
    );
    assert_eq!(
        manifest_diff.deleted[0].path,
        fixture_root.join("src/nested/data.txt")
    );

    cleanup_db(&db_path);
    cleanup_workspace(&fixture_root);
    Ok(())
}

#[test]
fn index_materializes_authoritative_retrieval_projection_heads() -> FriggResult<()> {
    let db_path = temp_db_path("index-materializes-retrieval-projections");
    let workspace_root = temp_workspace_root("index-materializes-retrieval-projections");
    prepare_workspace(
        &workspace_root,
        &[
            (
                "Cargo.toml",
                "[package]\nname = \"fixture\"\nversion = \"0.1.0\"\n",
            ),
            ("src/main.rs", "fn main() {}\n"),
            ("tests/main_test.rs", "#[test]\nfn main_test() {}\n"),
        ],
    )?;

    let semantic_runtime = SemanticRuntimeConfig {
        enabled: false,
        provider: None,
        model: None,
        strict_mode: false,
        openai_compat_endpoint: None,
    };
    let credentials = SemanticRuntimeCredentials {
        openai_api_key: None,
        gemini_api_key: None,
        openai_compat_api_key: None,
    };
    let summary = index_repository_with_runtime_config(
        "repo-001",
        &workspace_root,
        &db_path,
        IndexMode::Full,
        &semantic_runtime,
        &credentials,
    )?;

    let storage = Storage::new(&db_path);
    for family in [
        "path_witness",
        "test_subject",
        "entrypoint_surface",
        "subtree_coverage",
    ] {
        let head = storage
            .load_retrieval_projection_head_for_repository_snapshot_family(
                "repo-001",
                &summary.snapshot_id,
                family,
            )?
            .unwrap_or_else(|| panic!("expected retrieval projection head for family '{family}'"));
        assert_eq!(head.heuristic_version, 1);
    }
    let path_relation_head = storage
        .load_retrieval_projection_head_for_repository_snapshot_family(
            "repo-001",
            &summary.snapshot_id,
            "path_relation",
        )?
        .expect("expected path relation head");
    assert_eq!(path_relation_head.heuristic_version, 2);

    let path_surface_term_head = storage
        .load_retrieval_projection_head_for_repository_snapshot_family(
            "repo-001",
            &summary.snapshot_id,
            "path_surface_term",
        )?
        .expect("expected path surface term head");
    assert_eq!(path_surface_term_head.heuristic_version, 2);

    let path_anchor_sketch_head = storage
        .load_retrieval_projection_head_for_repository_snapshot_family(
            "repo-001",
            &summary.snapshot_id,
            "path_anchor_sketch",
        )?
        .expect("expected path anchor sketch head");
    assert_eq!(path_anchor_sketch_head.heuristic_version, 2);
    assert!(
        !storage
            .load_path_witness_projections_for_repository_snapshot(
                "repo-001",
                &summary.snapshot_id
            )?
            .is_empty()
    );
    assert!(
        !storage
            .load_path_relation_projections_for_repository_snapshot(
                "repo-001",
                &summary.snapshot_id
            )?
            .is_empty()
    );
    assert!(
        !storage
            .load_path_surface_term_projections_for_repository_snapshot(
                "repo-001",
                &summary.snapshot_id,
            )?
            .is_empty()
    );

    cleanup_workspace(&workspace_root);
    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn index_stores_the_relations_of_scip_files() -> FriggResult<()> {
    let db_path = temp_db_path("index-materializes-retrieval-projections-scip");
    let workspace_root = temp_workspace_root("index-materializes-retrieval-projections-scip");
    prepare_workspace(
        &workspace_root,
        &[
            (
                "src/a.rs",
                "pub struct User;\nimpl User { pub fn helper() {} }\n",
            ),
            ("src/base.rs", "pub struct Entity;\n"),
            (
                ".frigg/scip/fixture.json",
                "{\n  \"documents\": [\n    {\n      \"relative_path\": \"src/a.rs\",\n      \"occurrences\": [\n        { \"symbol\": \"scip-rust pkg repo#User\", \"range\": [0, 11, 15], \"symbol_roles\": 1 }\n      ],\n      \"symbols\": [\n        {\n          \"symbol\": \"scip-rust pkg repo#User\",\n          \"display_name\": \"User\",\n          \"kind\": \"struct\",\n          \"relationships\": [\n            { \"symbol\": \"scip-rust pkg repo#Entity\", \"is_reference\": true },\n            { \"symbol\": \"scip-rust pkg repo#Entity\", \"is_implementation\": true }\n          ]\n        }\n      ]\n    },\n    {\n      \"relative_path\": \"src/base.rs\",\n      \"occurrences\": [\n        { \"symbol\": \"scip-rust pkg repo#Entity\", \"range\": [0, 11, 17], \"symbol_roles\": 1 }\n      ],\n      \"symbols\": [\n        { \"symbol\": \"scip-rust pkg repo#Entity\", \"display_name\": \"Entity\", \"kind\": \"struct\", \"relationships\": [] }\n      ]\n    }\n  ]\n}\n",
            ),
        ],
    )?;

    let semantic_runtime = SemanticRuntimeConfig {
        enabled: false,
        provider: None,
        model: None,
        strict_mode: false,
        openai_compat_endpoint: None,
    };
    let credentials = SemanticRuntimeCredentials {
        openai_api_key: None,
        gemini_api_key: None,
        openai_compat_api_key: None,
    };
    let summary = index_repository_with_runtime_config(
        "repo-001",
        &workspace_root,
        &db_path,
        IndexMode::Full,
        &semantic_runtime,
        &credentials,
    )?;

    let storage = Storage::new(&db_path);
    let path_relations = storage
        .load_path_relation_projections_for_repository_snapshot("repo-001", &summary.snapshot_id)?;
    assert!(
        path_relations
            .iter()
            .any(|relation| relation.evidence_source == "scip"),
        "expected at least one SCIP-backed relation row: {path_relations:?}"
    );

    cleanup_workspace(&workspace_root);
    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn changed_only_index_stores_the_same_projections_as_a_fresh_full_index() -> FriggResult<()> {
    let db_path = temp_db_path("index-source-facts-reuse");
    let workspace_root = temp_workspace_root("index-source-facts-reuse");
    let original_mailer = "<?php\nnamespace App;\nclass Mailer { public function send() {} }\n";
    prepare_workspace(
        &workspace_root,
        &[
            ("app/Mailer.php", original_mailer),
            (
                "app/Invoice.php",
                "<?php\nnamespace App;\nclass Invoice {\n    public function mail() { return [new Mailer(), [Mailer::class, 'send'], Queue::class, \\Bill::class]; }\n}\n",
            ),
            (
                "resources/views/layout.blade.php",
                "@yield('body')\n<x-slot:footer></x-slot:footer>\n",
            ),
            (
                "resources/views/invoice.blade.php",
                "@extends('layout')\n@section('body')\n@include('layout')\n@endsection\n",
            ),
            ("src/lib.rs", "pub struct Ledger;\npub fn main() {}\n"),
            (
                "app/Report.php",
                "<?php\nnamespace Reports {\n    class Report {}\n    class Bill {}\n}\n",
            ),
        ],
    )?;

    let assert_same_as_fresh_index = |step: &str| {
        let changed = assert_changed_run_equals_new_index(&workspace_root, &db_path, step)?;
        let relations = Storage::new(&db_path)
            .load_path_relation_projections_for_repository_snapshot(
                "repo-001",
                &changed.snapshot_id,
            )?;
        let refers_to_symbols = relations.iter().any(|row| row.evidence_source == "ast");
        assert_eq!(refers_to_symbols, step != "delete", "{step}");
        FriggResult::Ok((changed.snapshot_id, relations))
    };
    let mailer = workspace_root.join("app/Mailer.php");
    let queue = workspace_root.join("app/Queue.php");

    assert_same_as_fresh_index("first index")?;
    let edited_mailer = original_mailer.replace("send()", "deliver() {} public function send()");
    fs::write(&mailer, edited_mailer).map_err(FriggError::Io)?;
    assert_same_as_fresh_index("edit")?;
    // Simulate an interrupted run that left one file without facts.
    let conn = rusqlite::Connection::open(&db_path).expect("open index database");
    let removed = conn.execute(
        "DELETE FROM current_facts WHERE path = 'app/Report.php'",
        [],
    );
    assert_eq!(removed, Ok(1));
    drop(conn);
    fs::write(&mailer, original_mailer).map_err(FriggError::Io)?;
    assert_same_as_fresh_index("undo")?;
    let ledger = workspace_root.join("src/lib.rs");
    fs::write(&ledger, b"pub struct Ledger; // \xff\n").map_err(FriggError::Io)?;
    assert_same_as_fresh_index("text that is not UTF-8")?;
    // Moving a declaration can change its identity even if the name is unchanged.
    for (path, from, to, relates_to_report) in [
        ("app/Mailer.php", "class", "// Sends mail.\nclass", false),
        ("app/Invoice.php", "class", "// Bills.\nclass", false),
        ("app/Invoice.php", "Queue::", "\\Reports\\Report::", true),
        ("app/Invoice.php", "new Mailer(), ", "", false),
        (
            "app/Report.php",
            "Reports {\n    class Report",
            "App {\n    class Queue",
            true,
        ),
        // The names and their order stay, but the class leaves its namespace.
        (
            "app/Report.php",
            "    class Bill",
            "}\nnamespace {\n    class Bill",
            true,
        ),
        (
            "resources/views/invoice.blade.php",
            "@include('layout')",
            "@include('Reports')",
            true,
        ),
        (
            "resources/views/invoice.blade.php",
            "@include('layout')",
            "",
            false,
        ),
    ] {
        let file = workspace_root.join(path);
        let text = fs::read_to_string(&file).map_err(FriggError::Io)?;
        assert!(text.contains(from), "{path}: {from}");
        fs::write(&file, text.replace(from, to)).map_err(FriggError::Io)?;
        let step = format!("{path}: {from} -> {to}");
        let (edited, relations) = assert_same_as_fresh_index(&step)?;
        let mut from_symbols = relations.iter().filter(|row| row.evidence_source == "ast");
        let to_report = from_symbols.any(|row| row.dst_path == "app/Report.php");
        assert_eq!(to_report, relates_to_report, "{step}");

        let conn = rusqlite::Connection::open(&db_path).expect("open index database");
        let stopped = "DELETE FROM retrieval_projection_head WHERE snapshot_id = ?1";
        conn.execute(stopped, [&edited]).expect("drop the rows");
        assert_same_as_fresh_index(&format!("{step}, after a run that stored no rows"))?;

        fs::write(&file, text).map_err(FriggError::Io)?;
        let (undone, _) = assert_same_as_fresh_index(&format!("undo {step}"))?;
        let rows_of_the_edit = "UPDATE retrieval_projection_head AS head
             SET (row_count, blocks, blocks_hash, outdated_paths) =
                 (SELECT row_count, blocks, blocks_hash, json_array(?1)
                  FROM retrieval_projection_head
                  WHERE snapshot_id = ?2 AND family = head.family)
             WHERE snapshot_id = ?3";
        conn.execute(rows_of_the_edit, [path, &edited, &undone])
            .expect("store the rows of the edit for the undone text");
        assert_same_as_fresh_index(&format!("undo {step}, after a run that read the edit"))?;
    }
    let guide = workspace_root.join("app/Invoice.md");
    fs::write(&guide, "# Invoice\n").map_err(FriggError::Io)?;
    assert_same_as_fresh_index("add a file without symbols")?;
    fs::write(&guide, "# Invoices\n").map_err(FriggError::Io)?;
    assert_same_as_fresh_index("edit a file without symbols")?;
    let conn = rusqlite::Connection::open(&db_path).expect("open index database");
    let damage = || {
        let damaged = conn.execute(
            "UPDATE row_block SET rows = replace(rows, 'Mailer', 'Nailer')
             WHERE id IN (SELECT value FROM retrieval_projection_head AS head, json_each(head.blocks))",
            [],
        );
        assert!(damaged.is_ok_and(|blocks| blocks > 0));
    };
    damage();
    fs::write(&guide, "# Invoicing\n").map_err(FriggError::Io)?;
    assert_same_as_fresh_index("edit one file after the rows of others were damaged")?;
    damage();
    let notes = workspace_root.join("app/Notes.md");
    fs::write(&notes, "# Notes\n").map_err(FriggError::Io)?;
    assert_same_as_fresh_index("add a file after the rows of others were damaged")?;
    fs::remove_file(&notes).map_err(FriggError::Io)?;
    fs::remove_file(&guide).map_err(FriggError::Io)?;
    assert_same_as_fresh_index("remove files without symbols")?;
    fs::write(&mailer, original_mailer.replace("Mailer", "Queue")).map_err(FriggError::Io)?;
    fs::rename(&mailer, &queue).map_err(FriggError::Io)?;
    assert_same_as_fresh_index("rename a class that an unchanged file refers to")?;
    fs::remove_file(&queue).map_err(FriggError::Io)?;
    assert_same_as_fresh_index("delete")?;

    // An extractor change invalidates stored facts even for untouched files.
    let conn = rusqlite::Connection::open(&db_path).expect("open index database");
    conn.execute_batch(
        "UPDATE current_facts SET content_key = '0.0.0/' || content_key;
         UPDATE source_facts SET content_key = '0.0.0/' || content_key,
                                 facts = CAST('{\"symbols\":[],\"evidence\":null}' AS BLOB)",
    )
    .expect("age stored facts");
    drop(conn);
    fs::write(&mailer, original_mailer).map_err(FriggError::Io)?;
    assert_same_as_fresh_index("facts of another extractor version")?;

    cleanup_workspace(&workspace_root);
    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn a_file_keeps_the_same_relations_when_its_code_only_moves() -> FriggResult<()> {
    let db_path = temp_db_path("index-relations-of-moved-code");
    let workspace_root = temp_workspace_root("index-relations-of-moved-code");
    // Exceed the per-file relation limit.
    let names = (0..12)
        .rev()
        .map(|number| format!("Kit{number:02}"))
        .collect::<Vec<_>>();
    let classes = names.iter().map(|name| format!("class {name} {{}}\n"));
    let kits = format!("<?php\nnamespace App;\n{}", classes.collect::<String>());
    let references = names.iter().map(|name| format!("{name}::class, "));
    let hub = format!(
        "<?php\nnamespace App;\nclass Hub {{ function all() {{ return [{}]; }} }}\n",
        references.collect::<String>()
    );
    prepare_workspace(&workspace_root, &[("Hub.php", &hub), ("Kits.php", &kits)])?;
    let kept_classes = |step: &str| {
        let run = assert_changed_run_equals_new_index(&workspace_root, &db_path, step)?;
        let relations = Storage::new(&db_path)
            .load_path_relation_projections_for_repository_snapshot("repo-001", &run.snapshot_id)?;
        let from_symbols = relations
            .into_iter()
            .filter(|row| row.evidence_source == "ast");
        let terms = from_symbols.map(|row| row.shared_terms.join(" "));
        FriggResult::Ok(terms.collect::<Vec<_>>())
    };

    let first_eight = (0..8).map(|number| format!("kit{number:02}"));
    let first_eight = first_eight.collect::<Vec<_>>();
    assert_eq!(kept_classes("first index")?, first_eight);
    for (file, text) in [("Kits.php", kits), ("Hub.php", hub)] {
        let moved = text.replacen("<?php\n", "<?php\n// Moved down.\n", 1);
        fs::write(workspace_root.join(file), moved).map_err(FriggError::Io)?;
        assert_eq!(kept_classes(file)?, first_eight);
    }

    cleanup_workspace(&workspace_root);
    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn an_edited_name_changes_the_relations_of_files_that_use_it() -> FriggResult<()> {
    let db_path = temp_db_path("index-relations-by-name");
    let workspace_root = temp_workspace_root("index-relations-by-name");
    prepare_workspace(
        &workspace_root,
        &[
            (
                "app/Mailer.php",
                "<?php\nnamespace App;\nclass Mailer { function send() {} }\n",
            ),
            ("app/Report.php", "<?php\nnamespace App;\nclass Report {}\n"),
            (
                "app/Invoice.php",
                "<?php\nnamespace App;\nclass Invoice { function mail() { return [Mailer::class, 'send']; } }\n",
            ),
            (
                "app/composer.php",
                "<?php\nclass Server { function run() { return new \\App\\mailer(); } }\n",
            ),
            (
                "tests/MailerTest.php",
                "<?php\nclass MailerTest { function test() { return new \\App\\Mailer(); } }\n",
            ),
            (
                "resources/views/report.blade.php",
                "@section('body')\n@include('Reports')\n@endsection\n",
            ),
            ("app/composer.json", "{}\n"),
            (
                ".frigg/scip/fixture.json",
                r#"{"documents": [
                    {"relative_path": "app/Invoice.php",
                     "occurrences": [{"symbol": "scip-php app Invoice#", "range": [2, 6, 13], "symbol_roles": 1},
                                     {"symbol": "scip-php app Report#", "range": [2, 40, 46], "symbol_roles": 0}],
                     "symbols": [{"symbol": "scip-php app Invoice#", "kind": "class", "relationships": []}]},
                    {"relative_path": "app/Report.php",
                     "occurrences": [{"symbol": "scip-php app Report#", "range": [2, 6, 12], "symbol_roles": 1},
                                     {"symbol": "scip-php app Invoice#", "range": [2, 13, 14], "symbol_roles": 0}],
                     "symbols": [{"symbol": "scip-php app Report#", "kind": "class", "relationships": []}]}
                ]}"#,
            ),
        ],
    )?;
    let relations = |step: &str| {
        let run = assert_changed_run_equals_new_index(&workspace_root, &db_path, step)?;
        Storage::new(&db_path)
            .load_path_relation_projections_for_repository_snapshot("repo-001", &run.snapshot_id)
    };
    let from_symbols = |step: &str| {
        let rows = relations(step)?.into_iter();
        let rows = rows.filter(|row| row.evidence_source == "ast");
        let rows = rows.map(|row| {
            let [source, target] = [&row.src_path, &row.dst_path]
                .map(|path| path.rsplit('/').next().unwrap_or_default());
            format!("{source} -> {target} {}", row.shared_terms.join(" "))
        });
        FriggResult::Ok(rows.collect::<Vec<_>>())
    };

    // Path and SCIP edges must survive changes to syntax-derived relations.
    let first = relations("first index")?;
    for (evidence, path) in [
        ("path", "app/composer.php"),
        ("path", "tests/MailerTest.php"),
        ("scip", "app/Invoice.php"),
        ("scip", "app/Report.php"),
    ] {
        let mut of_file = first.iter().filter(|row| row.src_path == path);
        assert!(of_file.any(|row| row.evidence_source == evidence), "{path}");
    }

    let mail = "Invoice.php -> Mailer.php mailer";
    let send = "Invoice.php -> Mailer.php send";
    let serve = "composer.php -> Mailer.php mailer";
    let test = "MailerTest.php -> Mailer.php mailer";
    let all = [mail, send, serve, test];
    assert_eq!(from_symbols("nothing changed")?, all);
    type Edit = (&'static str, &'static str, &'static str);
    let steps: [(&[Edit], &[&str]); 9] = [
        (&[("app/Mailer.php", "class Mailer", "class Post")], &[]),
        // Exact spelling takes priority over a case-insensitive match.
        (&[("app/Mailer.php", "class Mailer", "class mailer")], &all),
        (
            &[("app/Report.php", "Report {}", "Report {} class mailer {}")],
            &[mail, send, "composer.php -> Report.php mailer", test],
        ),
        // Ambiguous class names suppress the relation.
        (
            &[("app/Report.php", "Report {}", "Report {} class Mailer {}")],
            &[send],
        ),
        (
            &[("app/Mailer.php", "send()", "deliver()")],
            &[mail, serve, test],
        ),
        // A function with the same name is not a class target.
        (
            &[(
                "app/Mailer.php",
                "class Mailer { function send() {} }",
                "function Mailer() {}",
            )],
            &[],
        ),
        (
            &[("app/Report.php", "namespace App", "namespace Reports")],
            &[
                mail,
                send,
                serve,
                "report.blade.php -> Report.php reports",
                test,
            ],
        ),
        // Simultaneous caller and target edits with unchanged caller names.
        (
            &[
                ("app/Mailer.php", "class Mailer", "class Post"),
                ("app/Invoice.php", "class", "// Bills.\nclass"),
            ],
            &[],
        ),
        (
            &[("app/Invoice.php", "Mailer::class, 'send'", "Report::class")],
            &["Invoice.php -> Report.php report", serve, test],
        ),
    ];
    for (edits, expected) in steps {
        let mut texts = Vec::new();
        for (path, from, to) in edits {
            let file = workspace_root.join(path);
            let text = fs::read_to_string(&file).map_err(FriggError::Io)?;
            assert!(text.contains(from), "{path}: {from}");
            fs::write(&file, text.replace(from, to)).map_err(FriggError::Io)?;
            texts.push((file, text));
        }
        assert_eq!(from_symbols(&format!("{edits:?}"))?, expected, "{edits:?}");
        for (file, text) in texts {
            fs::write(file, text).map_err(FriggError::Io)?;
        }
        assert_eq!(from_symbols(&format!("undo {edits:?}"))?, all, "{edits:?}");
    }

    // Restoring the file must restore its SCIP relations too.
    let relates_report = |step: &str| {
        let mut rows = relations(step)?.into_iter();
        let ends = ("app/Invoice.php", "app/Report.php");
        FriggResult::Ok(rows.any(|row| (row.src_path.as_str(), row.dst_path.as_str()) == ends))
    };
    let report = workspace_root.join("app/Report.php");
    let text = fs::read_to_string(&report).map_err(FriggError::Io)?;
    fs::remove_file(&report).map_err(FriggError::Io)?;
    assert!(!relates_report("a file of the SCIP files is gone")?);
    fs::write(&report, text).map_err(FriggError::Io)?;
    assert!(relates_report("it is back")?);

    cleanup_workspace(&workspace_root);
    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn new_and_removed_files_change_the_relations_of_other_files() -> FriggResult<()> {
    let db_path = temp_db_path("index-relations-by-file");
    let workspace_root = temp_workspace_root("index-relations-by-file");
    let mailer = "<?php\nnamespace App;\nclass Mailer {}\n";
    let invoice = "<?php\nnamespace App;\nclass Invoice { function mail() { return [Mailer::class, Queue::class]; } }\n";
    // Class references exhaust the relation budget, displacing path edges.
    // `app-kits` sorts before `app/` as text but after `app` as a path component.
    let kits = (0..8).map(|number| {
        let text = format!("<?php\nnamespace Kits;\nclass Kit{number} {{}}\n");
        (format!("app-kits/Kit{number}.php"), text)
    });
    let kits = kits.collect::<Vec<_>>();
    let references = (0..8).map(|number| format!("\\Kits\\Kit{number}::class, "));
    let composer = format!(
        "<?php\nclass Composer {{ function all() {{ return [{}]; }} }}\n",
        references.collect::<String>()
    );
    let mut files = vec![
        ("app/Mailer.php", mailer),
        ("app/Invoice.php", invoice),
        ("app/composer.php", &composer),
        ("app/composer.json", "{}\n"),
        ("tests/MailerTest.php", "<?php\nclass MailerTest {}\n"),
        ("README.md", "# App\n"),
    ];
    let kits = kits.iter();
    files.extend(kits.map(|(path, text)| (path.as_str(), text.as_str())));
    prepare_workspace(&workspace_root, &files)?;

    let relations = |step: &str| {
        let run = assert_changed_run_equals_new_index(&workspace_root, &db_path, step)?;
        let rows = Storage::new(&db_path)
            .load_path_relation_projections_for_repository_snapshot("repo-001", &run.snapshot_id)?;
        let to = |source: &str, evidence: &str| {
            let rows = rows.iter();
            rows.filter(|row| row.src_path == source && row.evidence_source == evidence)
                .map(|row| row.dst_path.clone())
                .collect::<Vec<_>>()
        };
        let targets = [to("app/Invoice.php", "ast"), to("app/composer.php", "path")].concat();
        FriggResult::Ok((run.snapshot_id, targets))
    };
    let write = |path: &str, text: &str| {
        let file = workspace_root.join(path);
        fs::create_dir_all(file.parent().expect("folder of the file")).map_err(FriggError::Io)?;
        fs::write(file, text).map_err(FriggError::Io)
    };
    let remove = |path: &str| fs::remove_file(workspace_root.join(path)).map_err(FriggError::Io);

    let queue = "<?php\nnamespace App;\nclass Queue {}\n";
    assert_eq!(relations("first index")?.1, ["app/Mailer.php"]);
    write("app/Queue.php", queue)?;
    assert_eq!(
        relations("a class that a file already refers to")?.1,
        ["app/Mailer.php", "app/Queue.php"]
    );
    write("lib/Queue.php", queue)?;
    assert_eq!(relations("the same class again")?.1, ["app/Mailer.php"]);
    remove("app/Queue.php")?;
    assert_eq!(
        relations("only the second one is left")?.1,
        ["app/Mailer.php", "lib/Queue.php"]
    );
    remove("lib/Queue.php")?;
    remove("app/Mailer.php")?;
    write("app/mail/Mailer.php", mailer)?;
    assert_eq!(relations("a moved class")?.1, ["app/mail/Mailer.php"]);

    remove("app-kits/Kit3.php")?;
    assert_eq!(
        relations("one relation less")?.1,
        ["app/mail/Mailer.php", "app/composer.json"]
    );
    write("app/kit/composer.json", "{}\n")?;
    assert_eq!(
        relations("a file with a relation that follows from its path")?.1,
        ["app/mail/Mailer.php", "app/composer.json"]
    );
    remove("app/composer.json")?;
    assert_eq!(
        relations("the next one gets its place")?.1,
        ["app/mail/Mailer.php", "app/kit/composer.json"]
    );
    write("tests/InvoiceTest.php", "<?php\nclass InvoiceTest {}\n")?;
    write("docs/invoice.md", "# Invoices\n")?;
    relations("a test and a text")?;

    // Simulate deletion after facts were stored but before projection rows were published.
    write("app/mail/Mailer.php", queue)?;
    let (edited, targets) = relations("a class in place of another")?;
    assert_eq!(targets, ["app/mail/Mailer.php", "app/kit/composer.json"]);
    rusqlite::Connection::open(&db_path)
        .and_then(|conn| {
            conn.execute(
                "DELETE FROM retrieval_projection_head WHERE snapshot_id = ?1",
                [&edited],
            )
        })
        .expect("drop the rows");
    remove("app/mail/Mailer.php")?;
    assert_eq!(
        relations("removed after a run that stored no rows")?.1,
        ["app/kit/composer.json"]
    );

    remove("app-kits/Kit4.php")?;
    assert_eq!(
        relations("room for another relation")?.1,
        ["app/kit/composer.json"]
    );
    write("app/box/composer.json", "{}\n")?;
    assert_eq!(
        relations("a new file takes the room")?.1,
        ["app/box/composer.json", "app/kit/composer.json"]
    );

    cleanup_workspace(&workspace_root);
    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn a_new_runtime_file_relates_to_its_entrypoint_and_its_package() -> FriggResult<()> {
    let db_path = temp_db_path("index-runtime-companion");
    let workspace_root = temp_workspace_root("index-runtime-companion");
    // `manage.py` supplies both an entrypoint and a relation target for sibling files.
    let files = [
        ("packages/shop/src/main.rs", "fn main() {}\n"),
        ("packages/shop/src/package.json", "{}\n"),
        ("packages/shop/tests/helper.py", "class Helper: pass\n"),
        ("packages/shop/tests/manage.py", "class Manage: pass\n"),
    ];
    prepare_workspace(&workspace_root, &files)?;
    let relations = |step: &str| {
        let run = assert_changed_run_equals_new_index(&workspace_root, &db_path, step)?;
        let rows = Storage::new(&db_path)
            .load_path_relation_projections_for_repository_snapshot("repo-001", &run.snapshot_id)?;
        let rows = rows.iter().map(|row| {
            let [src, dst] =
                [&row.src_path, &row.dst_path].map(|path| path.replace("packages/shop/", ""));
            format!("{src} {} {dst}", row.relation_kind)
        });
        FriggResult::Ok(rows.collect::<Vec<_>>())
    };

    let without = relations("first index")?;
    assert_eq!(
        without,
        [
            "src/main.rs companion_surface src/package.json",
            "src/main.rs entrypoint_config src/package.json",
            "tests/helper.py test_subject src/package.json",
            "tests/manage.py test_subject src/package.json",
            "tests/manage.py companion_surface tests/helper.py",
        ]
    );
    let cart = workspace_root.join("packages/shop/src/cart.rs");
    fs::write(&cart, "struct Cart;\n").map_err(FriggError::Io)?;
    let mut new = relations("a new file")?;
    new.retain(|relation| !without.contains(relation));
    assert_eq!(
        new,
        [
            "src/cart.rs companion_surface src/package.json",
            "src/main.rs companion_surface src/cart.rs",
        ]
    );
    fs::remove_file(cart).map_err(FriggError::Io)?;
    assert_eq!(relations("the file is gone")?, without);

    cleanup_workspace(&workspace_root);
    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn files_at_the_edges_of_stored_blocks_come_and_go() -> FriggResult<()> {
    let db_path = temp_db_path("index-block-edges");
    let workspace_root = temp_workspace_root("index-block-edges");
    let text = |number: usize| format!("# Chapter {number}\n");
    let names = (0..300)
        .map(|number| format!("docs/{number:03}.md"))
        .collect::<Vec<_>>();
    let texts = (0..300).map(text).collect::<Vec<_>>();
    let files = names.iter().map(String::as_str);
    prepare_workspace(
        &workspace_root,
        &files
            .zip(texts.iter().map(String::as_str))
            .collect::<Vec<_>>(),
    )?;
    let first =
        assert_changed_run_equals_new_index(&workspace_root, &db_path, "first index")?.snapshot_id;

    // The first file of each block, and the one after it.
    let edges = rusqlite::Connection::open(&db_path)
        .expect("open index database")
        .prepare(
            "SELECT json_extract(rows, '$[0][0]'), json_extract(rows, '$[1][0]')
             FROM retrieval_projection_head AS head, json_each(head.blocks) AS entry
             JOIN row_block AS block ON block.id = entry.value
             WHERE snapshot_id = ?1 AND head.family = 'path_surface_term'",
        )
        .and_then(|mut query| {
            query
                .query_map([first], |row| Ok((row.get(0)?, row.get(1)?)))?
                .collect::<rusqlite::Result<Vec<(String, Option<String>)>>>()
        })
        .expect("read the edges of blocks");
    assert!(edges.len() > 3, "{edges:?}");
    let change = |files: &[&String], exist: bool| {
        files.iter().try_for_each(|file| {
            let path = workspace_root.join(file);
            if exist {
                fs::write(path, "# Chapter\n")
            } else {
                fs::remove_file(path)
            }
        })
    };
    let firsts = edges.iter().map(|(first, _)| first).collect::<Vec<_>>();
    let seconds = edges.iter().filter_map(|(_, second)| second.as_ref());
    let seconds = seconds.collect::<Vec<_>>();
    for (files, step) in [
        (&firsts[2..3], "one first file"),
        (&firsts[..], "all first files"),
        (&seconds[..], "the files after them"),
    ] {
        for exist in [false, true] {
            change(files, exist).map_err(FriggError::Io)?;
            let step = format!("{step}, exist: {exist}");
            assert_changed_run_equals_new_index(&workspace_root, &db_path, &step)?;
        }
    }

    cleanup_workspace(&workspace_root);
    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn files_that_change_while_an_index_run_reads_them_are_read_again_by_the_next() -> FriggResult<()> {
    let texts = |version: &str| {
        [
            ("README.md", format!("# Ledger {version}\n")),
            (
                "app/Mailer.php",
                format!("<?php\nclass Mailer{version} {{}}\n"),
            ),
        ]
    };
    for keeps_time in [false, true] {
        let db_path = temp_db_path("index-files-change-while-read");
        let workspace_root = temp_workspace_root("index-files-change-while-read");
        let write = |version: &str| {
            for (path, text) in texts(version) {
                fs::write(workspace_root.join(path), text).expect("write source");
            }
        };
        prepare_workspace(
            &workspace_root,
            &[("README.md", ""), ("app/Mailer.php", "")],
        )?;
        index_repository_without_semantic(
            "repo-001",
            &workspace_root,
            &db_path,
            IndexMode::ChangedOnly,
        )?;

        write("One");
        let times = texts("").map(|(path, _)| {
            let metadata = fs::metadata(workspace_root.join(path)).expect("read metadata");
            metadata.modified().expect("read modification time")
        });
        let summary =
            index_repository_with_runtime_config_and_dirty_paths_and_progress_and_commit_callback(
                "repo-001",
                &workspace_root,
                &db_path,
                IndexMode::ChangedOnly,
                &SemanticRuntimeConfig::default(),
                &SemanticRuntimeCredentials::default(),
                &[],
                |_| Ok(()),
                |_| {
                    // Change the source between manifest construction and projection extraction.
                    write("Two");
                    Ok(())
                },
                |_| {},
            )?;
        let rows = stored_projections(&db_path, &summary.snapshot_id).concat();
        assert!(
            rows.contains("MailerTwo") && !rows.contains("MailerOne"),
            "{rows}"
        );

        write("One");
        if keeps_time {
            for ((path, _), time) in texts("").into_iter().zip(times) {
                fs::File::options()
                    .write(true)
                    .open(workspace_root.join(path))
                    .and_then(|file| file.set_modified(time))
                    .expect("set modification time");
            }
        }
        let next = assert_changed_run_equals_new_index(
            &workspace_root,
            &db_path,
            &format!("keeps time: {keeps_time}"),
        )?;
        assert_eq!(next.snapshot_id == summary.snapshot_id, keeps_time);

        cleanup_workspace(&workspace_root);
        cleanup_db(&db_path);
    }
    Ok(())
}

#[test]
fn every_index_run_names_the_files_on_which_the_parser_gives_up() -> FriggResult<()> {
    let db_path = temp_db_path("index-parser-gives-up");
    let workspace_root = temp_workspace_root("index-parser-gives-up");
    prepare_workspace(
        &workspace_root,
        &[
            ("src/Endless.java", "($($(|$(|$(|n;"),
            ("src/Broken.java", "class Broken { void run( }"),
            ("src/Main.java", "class Main {}"),
        ],
    )?;
    let files_without_tree = |mode| -> FriggResult<Vec<(ManifestDiagnosticKind, PathBuf)>> {
        let summary =
            index_repository_without_semantic("repo-001", &workspace_root, &db_path, mode)?;
        let entries = summary.diagnostics.entries.into_iter();
        Ok(entries
            .filter_map(|entry| Some((entry.kind, entry.path?)))
            .collect())
    };
    let endless = workspace_root.join("src/Endless.java");
    let expected = [(ManifestDiagnosticKind::Parse, endless.clone())];

    assert_eq!(files_without_tree(IndexMode::Full)?, expected);
    assert_eq!(files_without_tree(IndexMode::Full)?, expected);
    assert_eq!(files_without_tree(IndexMode::ChangedOnly)?, expected);
    let stored_at = || {
        rusqlite::Connection::open(&db_path)
            .and_then(|conn| {
                conn.query_row(
                    "SELECT rowid FROM source_facts WHERE path = 'src/Endless.java'",
                    [],
                    |row| row.get::<_, i64>(0),
                )
            })
            .expect("a file without a tree should be remembered")
    };
    let first_stored_at = stored_at();
    fs::write(workspace_root.join("src/Main.java"), "class Start {}").map_err(FriggError::Io)?;
    assert_eq!(files_without_tree(IndexMode::ChangedOnly)?, expected);
    assert_eq!(
        stored_at(),
        first_stored_at,
        "it should not be parsed again"
    );
    // Cross the branch-switch threshold to retain the current parse results.
    for number in 0..150 {
        let file = workspace_root.join(format!("src/Part{number}.java"));
        fs::write(file, format!("class Part{number} {{}}")).map_err(FriggError::Io)?;
    }
    fs::write(&endless, "class Endless {}").map_err(FriggError::Io)?;
    assert_eq!(files_without_tree(IndexMode::ChangedOnly)?, []);
    assert_eq!(stored_at(), first_stored_at, "it should still be there");

    cleanup_workspace(&workspace_root);
    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn stored_projections_follow_scip_files_that_change_after_an_index() -> FriggResult<()> {
    let db_path = temp_db_path("index-scip-follows-files");
    let workspace_root = temp_workspace_root("index-scip-follows-files");
    prepare_workspace(
        &workspace_root,
        &[
            ("src/user.rs", "pub struct User;\n"),
            ("src/order.rs", "use crate::user::User;\n"),
            ("src/invoice.rs", "use crate::user::User;\n"),
        ],
    )?;
    let scip_file = workspace_root.join(".frigg/scip/rust.json");
    fs::create_dir_all(workspace_root.join(".frigg/scip")).map_err(FriggError::Io)?;
    let relate_user_to = |path: &str| {
        let scip = format!(
            r#"{{"documents": [
                {{"relative_path": "src/user.rs",
                  "occurrences": [{{"symbol": "pkg user/User#", "range": [0, 11, 15], "symbol_roles": 1}}],
                  "symbols": [{{"symbol": "pkg user/User#", "display_name": "User", "kind": "struct"}}]}},
                {{"relative_path": "{path}",
                  "occurrences": [{{"symbol": "pkg user/User#", "range": [0, 17, 21]}}]}}
            ]}}"#
        );
        fs::write(&scip_file, scip).map_err(FriggError::Io)
    };
    let index =
        |mode| index_repository_without_semantic("repo-001", &workspace_root, &db_path, mode);
    let refresh = || {
        crate::indexer::refresh_projections_after_scip_change("repo-001", &workspace_root, &db_path)
    };
    let related_files = |snapshot_id: &str| -> FriggResult<Vec<String>> {
        let fresh_db_path = temp_db_path("index-scip-fresh");
        let fresh = index_repository_without_semantic(
            "repo-001",
            &workspace_root,
            &fresh_db_path,
            IndexMode::Full,
        )?;
        assert_eq!(
            stored_projections(&db_path, snapshot_id),
            stored_projections(&fresh_db_path, &fresh.snapshot_id)
        );
        cleanup_db(&fresh_db_path);
        Ok(Storage::new(&db_path)
            .load_path_relation_projections_for_repository_snapshot("repo-001", snapshot_id)?
            .into_iter()
            .filter(|row| row.evidence_source == "scip")
            .map(|row| row.dst_path)
            .collect())
    };

    let snapshot_id = index(IndexMode::Full)?.snapshot_id;
    assert!(!refresh()?, "no SCIP files");
    let oversized = fs::File::create(&scip_file).map_err(FriggError::Io)?;
    oversized.set_len(64 << 20).map_err(FriggError::Io)?;
    assert!(
        !refresh()?,
        "a file above the size limit contributes nothing"
    );

    relate_user_to("src/order.rs")?;
    assert!(refresh()?, "generator wrote its first file");
    assert_eq!(related_files(&snapshot_id)?, ["src/order.rs"]);
    relate_user_to("src/order.rs")?;
    assert!(!refresh()?, "generator wrote the same content again");

    // A SCIP-only change must refresh projections without advancing the manifest.
    relate_user_to("src/invoice.rs")?;
    assert_eq!(index(IndexMode::ChangedOnly)?.snapshot_id, snapshot_id);
    assert_eq!(related_files(&snapshot_id)?, ["src/invoice.rs"]);
    fs::remove_file(&scip_file).map_err(FriggError::Io)?;
    assert_eq!(index(IndexMode::ChangedOnly)?.snapshot_id, snapshot_id);
    assert!(related_files(&snapshot_id)?.is_empty());

    // Concurrent source edits defer projection replacement to the next index run.
    let rows_before_edit = stored_projections(&db_path, &snapshot_id);
    relate_user_to("src/order.rs")?;
    let edited = "use crate::user::User;\npub struct Order;\n";
    fs::write(workspace_root.join("src/order.rs"), edited).map_err(FriggError::Io)?;
    assert!(!refresh()?, "a file was edited after the snapshot");
    assert_eq!(stored_projections(&db_path, &snapshot_id), rows_before_edit);
    let edited_snapshot_id = index(IndexMode::ChangedOnly)?.snapshot_id;
    assert_ne!(edited_snapshot_id, snapshot_id);
    assert_eq!(related_files(&edited_snapshot_id)?, ["src/order.rs"]);

    // Keep SCIP fixed while editing sources with and without definitions.
    for (path, edited) in [
        ("src/user.rs", "pub struct User;\npub struct Guest;\n"),
        (
            "src/order.rs",
            "use crate::user::User;\npub struct Orders;\n",
        ),
    ] {
        fs::write(workspace_root.join(path), edited).map_err(FriggError::Io)?;
        let edited_snapshot_id = index(IndexMode::ChangedOnly)?.snapshot_id;
        assert_eq!(
            related_files(&edited_snapshot_id)?,
            ["src/order.rs"],
            "{path}"
        );
    }

    cleanup_workspace(&workspace_root);
    cleanup_db(&db_path);
    Ok(())
}

/// Includes block boundaries so comparisons detect changes in storage layout.
fn stored_projections(db_path: &Path, snapshot_id: &str) -> Vec<String> {
    let conn = rusqlite::Connection::open(db_path).expect("open index database");
    let mut stmt = conn
        .prepare(
            "SELECT head.family, heuristic_version, row_count, scip_key, outdated_paths,
                    rows
             FROM retrieval_projection_head AS head, json_each(head.blocks) AS entry
             JOIN row_block AS block ON block.id = entry.value
             WHERE snapshot_id = ?1 ORDER BY head.family, entry.key",
        )
        .expect("prepare projection query");
    stmt.query_map([snapshot_id], |row| {
        Ok(format!(
            "{} v{} {} rows, scip '{}', outdated {}: {}",
            row.get::<_, String>(0)?,
            row.get::<_, i64>(1)?,
            row.get::<_, i64>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, String>(4)?,
            row.get::<_, String>(5)?,
        ))
    })
    .and_then(Iterator::collect)
    .expect("read stored projections")
}

pub(super) fn assert_changed_run_equals_new_index(
    workspace_root: &Path,
    db_path: &Path,
    step: &str,
) -> FriggResult<IndexSummary> {
    let new_db_path = temp_db_path("index-of-the-same-files");
    let index = |db_path, mode| {
        index_repository_without_semantic("repo-001", workspace_root, db_path, mode)
    };
    let changed = index(db_path, IndexMode::ChangedOnly)?;
    let new = index(&new_db_path, IndexMode::Full)?;
    assert_eq!(
        stored_projections(db_path, &changed.snapshot_id),
        stored_projections(&new_db_path, &new.snapshot_id),
        "{step}"
    );
    let source_facts = |db_path: &Path| {
        let session = Storage::new(db_path).open_session()?;
        let facts = session.load_source_facts("repo-001", |_| true)?.into_iter();
        let facts = facts.map(|record| (record.path, (record.content_key, record.facts)));
        let names = session.load_link_names("repo-001")?.into_iter();
        FriggResult::Ok((
            facts.collect::<BTreeMap<_, _>>(),
            names.collect::<BTreeMap<_, _>>(),
        ))
    };
    assert!(
        source_facts(db_path)? == source_facts(&new_db_path)?,
        "{step}"
    );
    cleanup_db(&new_db_path);
    Ok(changed)
}

#[test]
fn index_keeps_six_strongest_test_subject_links_with_ties_in_path_order() -> FriggResult<()> {
    let db_path = temp_db_path("index-test-subject-link-caps");
    let workspace_root = temp_workspace_root("index-test-subject-link-caps");
    prepare_workspace(
        &workspace_root,
        &[
            "src/gadget.rs",
            "src/widget_a.rs",
            "src/widget_b.rs",
            "src/widget_c.rs",
            "src/widget_d.rs",
            "src/widget_e.rs",
            "src/widget_f.rs",
            "src/widget_g.rs",
            "src/z/widget.rs",
            "tests/gadget_a_test.rs",
            "tests/gadget_b_test.rs",
            "tests/gadget_c_test.rs",
            "tests/gadget_d_test.rs",
            "tests/gadget_e_test.rs",
            "tests/gadget_f_test.rs",
            "tests/gadget_g_test.rs",
            "tests/widget_test.rs",
        ]
        .map(|path| (path, "fn fixture() {}\n")),
    )?;
    let summary = index_repository_with_runtime_config(
        "repo-001",
        &workspace_root,
        &db_path,
        IndexMode::Full,
        &SemanticRuntimeConfig::default(),
        &SemanticRuntimeCredentials::default(),
    )?;

    let links = Storage::new(&db_path)
        .load_test_subject_projections_for_repository_snapshot("repo-001", &summary.snapshot_id)?
        .into_iter()
        .map(|link| (link.test_path, link.subject_path))
        .collect::<Vec<_>>();
    // `src/z/widget.rs` sorts last but matches the test's stem, so it displaces a tied subject.
    assert_eq!(
        links,
        [
            ("tests/gadget_a_test.rs", "src/gadget.rs"),
            ("tests/gadget_b_test.rs", "src/gadget.rs"),
            ("tests/gadget_c_test.rs", "src/gadget.rs"),
            ("tests/gadget_d_test.rs", "src/gadget.rs"),
            ("tests/gadget_e_test.rs", "src/gadget.rs"),
            ("tests/gadget_f_test.rs", "src/gadget.rs"),
            ("tests/widget_test.rs", "src/widget_a.rs"),
            ("tests/widget_test.rs", "src/widget_b.rs"),
            ("tests/widget_test.rs", "src/widget_c.rs"),
            ("tests/widget_test.rs", "src/widget_d.rs"),
            ("tests/widget_test.rs", "src/widget_e.rs"),
            ("tests/widget_test.rs", "src/z/widget.rs"),
        ]
        .map(|(test, subject)| (test.to_owned(), subject.to_owned()))
    );

    cleanup_workspace(&workspace_root);
    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn index_keeps_eight_strongest_companion_relations_with_ties_in_path_order() -> FriggResult<()> {
    let db_path = temp_db_path("index-companion-relation-caps");
    let workspace_root = temp_workspace_root("index-companion-relation-caps");
    prepare_workspace(
        &workspace_root,
        &[
            "web/src/server.rs",
            "web/tests/server.rs",
            "web/tests/server_a_helpers.rs",
            "web/tests/server_b_helpers.rs",
            "web/tests/server_c_helpers.rs",
            "web/tests/server_d_helpers.rs",
            "web/tests/server_e_helpers.rs",
            "web/tests/server_f_helpers.rs",
            "web/tests/server_g_helpers.rs",
            "web/tests/server_h_helpers.rs",
            "web/tests/server_i_helpers.rs",
        ]
        .map(|path| (path, "fn fixture() {}\n")),
    )?;
    let summary = index_repository_with_runtime_config(
        "repo-001",
        &workspace_root,
        &db_path,
        IndexMode::Full,
        &SemanticRuntimeConfig::default(),
        &SemanticRuntimeCredentials::default(),
    )?;

    let companions = Storage::new(&db_path)
        .load_path_relation_projections_for_repository_snapshot("repo-001", &summary.snapshot_id)?
        .into_iter()
        .filter(|relation| relation.relation_kind == "companion_surface")
        .map(|relation| (relation.src_path, relation.dst_path, relation.score_hint))
        .collect::<Vec<_>>();
    let expected = [
        ("web/tests/server.rs", 100),
        ("web/tests/server_a_helpers.rs", 80),
        ("web/tests/server_b_helpers.rs", 80),
        ("web/tests/server_c_helpers.rs", 80),
        ("web/tests/server_d_helpers.rs", 80),
        ("web/tests/server_e_helpers.rs", 80),
        ("web/tests/server_f_helpers.rs", 80),
        ("web/tests/server_g_helpers.rs", 80),
    ]
    .map(|(path, score)| ("web/src/server.rs".to_owned(), path.to_owned(), score));
    assert_eq!(companions, expected);

    cleanup_workspace(&workspace_root);
    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn index_changed_only_repairs_missing_retrieval_projection_family_on_reused_snapshot()
-> FriggResult<()> {
    let db_path = temp_db_path("index-repairs-missing-retrieval-projection-family");
    let workspace_root = temp_workspace_root("index-repairs-missing-retrieval-projection-family");
    prepare_workspace(
        &workspace_root,
        &[
            (
                "Cargo.toml",
                "[package]\nname = \"fixture\"\nversion = \"0.1.0\"\n",
            ),
            ("src/main.rs", "fn main() {}\n"),
            ("tests/main_test.rs", "#[test]\nfn main_test() {}\n"),
        ],
    )?;

    let semantic_runtime = SemanticRuntimeConfig {
        enabled: false,
        provider: None,
        model: None,
        strict_mode: false,
        openai_compat_endpoint: None,
    };
    let credentials = SemanticRuntimeCredentials {
        openai_api_key: None,
        gemini_api_key: None,
        openai_compat_api_key: None,
    };
    let initial_summary = index_repository_with_runtime_config(
        "repo-001",
        &workspace_root,
        &db_path,
        IndexMode::Full,
        &semantic_runtime,
        &credentials,
    )?;

    let storage = Storage::new(&db_path);
    assert!(
        storage
            .missing_retrieval_projection_families_for_repository_snapshot(
                "repo-001",
                &initial_summary.snapshot_id,
            )?
            .is_empty()
    );
    assert!(
        !storage
            .load_path_relation_projections_for_repository_snapshot(
                "repo-001",
                &initial_summary.snapshot_id,
            )?
            .is_empty()
    );

    let conn = rusqlite::Connection::open(&db_path).map_err(|err| {
        FriggError::Internal(format!(
            "failed to open test db for retrieval projection family deletion: {err}"
        ))
    })?;
    conn.execute(
        "DELETE FROM retrieval_projection_head WHERE repository_id = ?1 AND snapshot_id = ?2 AND family = 'path_relation'",
        ("repo-001", initial_summary.snapshot_id.as_str()),
    )
    .map_err(|err| {
        FriggError::Internal(format!(
            "failed to delete path_relation head for reused snapshot repair test: {err}"
        ))
    })?;

    assert_eq!(
        storage.missing_retrieval_projection_families_for_repository_snapshot(
            "repo-001",
            &initial_summary.snapshot_id,
        )?,
        vec!["path_relation".to_owned()]
    );
    assert!(
        storage
            .load_path_relation_projections_for_repository_snapshot(
                "repo-001",
                &initial_summary.snapshot_id,
            )?
            .is_empty()
    );

    let changed_summary = index_repository_with_runtime_config(
        "repo-001",
        &workspace_root,
        &db_path,
        IndexMode::ChangedOnly,
        &semantic_runtime,
        &credentials,
    )?;
    assert_eq!(changed_summary.snapshot_id, initial_summary.snapshot_id);
    assert_eq!(changed_summary.files_changed, 0);
    assert!(
        storage
            .missing_retrieval_projection_families_for_repository_snapshot(
                "repo-001",
                &changed_summary.snapshot_id,
            )?
            .is_empty()
    );
    assert!(
        !storage
            .load_path_relation_projections_for_repository_snapshot(
                "repo-001",
                &changed_summary.snapshot_id,
            )?
            .is_empty()
    );

    cleanup_workspace(&workspace_root);
    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn incremental_roundtrip_changed_only_reports_zero_for_unchanged_workspace() -> FriggResult<()> {
    let db_path = temp_db_path("incremental-unchanged-db");
    let workspace_root = temp_workspace_root("incremental-unchanged-workspace");
    prepare_workspace(
        &workspace_root,
        &[("src/main.rs", "fn main() {}\n"), ("README.md", "hello\n")],
    )?;

    let full_summary =
        index_repository_without_semantic("repo-001", &workspace_root, &db_path, IndexMode::Full)?;
    let changed_summary = index_repository_without_semantic(
        "repo-001",
        &workspace_root,
        &db_path,
        IndexMode::ChangedOnly,
    )?;

    assert_eq!(full_summary.files_scanned, 2);
    assert_eq!(full_summary.files_changed, 2);
    assert_eq!(full_summary.files_deleted, 0);
    assert_eq!(full_summary.diagnostics.total_count(), 0);
    assert_eq!(changed_summary.files_scanned, 2);
    assert_eq!(changed_summary.files_changed, 0);
    assert_eq!(changed_summary.files_deleted, 0);
    assert_eq!(changed_summary.diagnostics.total_count(), 0);
    assert_eq!(changed_summary.snapshot_id, full_summary.snapshot_id);

    cleanup_workspace(&workspace_root);
    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn changed_only_index_returns_to_the_snapshot_of_an_earlier_file_state() -> FriggResult<()> {
    let db_path = temp_db_path("index-returns-to-earlier-state");
    let workspace_root = temp_workspace_root("index-returns-to-earlier-state");
    prepare_workspace(&workspace_root, &[("src/lib.rs", "pub struct User;\n")])?;
    let index = || {
        index_repository_without_semantic(
            "repo-001",
            &workspace_root,
            &db_path,
            IndexMode::ChangedOnly,
        )
    };

    let original = index()?.snapshot_id;
    let scratch_file = workspace_root.join("src/scratch.rs");
    fs::write(&scratch_file, "pub struct Scratch;\n").map_err(FriggError::Io)?;
    assert_ne!(index()?.snapshot_id, original);
    fs::remove_file(&scratch_file).map_err(FriggError::Io)?;
    assert_eq!(index()?.snapshot_id, original);

    // Restoring the file digests promotes the original snapshot id back to the head.
    let newest = Storage::new(&db_path).load_latest_manifest_for_repository("repo-001")?;
    assert_eq!(newest.map(|snapshot| snapshot.snapshot_id), Some(original));
    let unchanged = index()?;
    assert_eq!((unchanged.files_changed, unchanged.files_deleted), (0, 0));

    cleanup_workspace(&workspace_root);
    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn an_index_run_replaces_a_damaged_file_list() -> FriggResult<()> {
    let db_path = temp_db_path("index-damaged-file-list");
    let workspace_root = temp_workspace_root("index-damaged-file-list");
    prepare_workspace(
        &workspace_root,
        &[("a.rs", "pub fn a() {}\n"), ("b.rs", "pub fn b() {}\n")],
    )?;
    let index = || {
        let mode = IndexMode::ChangedOnly;
        let summary =
            index_repository_without_semantic("repo-001", &workspace_root, &db_path, mode)?;
        FriggResult::Ok((summary.changed_paths, summary.deleted_paths))
    };
    let damage = || {
        let conn = rusqlite::Connection::open(&db_path).expect("open index database");
        let damaged = conn.execute(
            "UPDATE row_block SET rows = replace(rows, 'b.rs', 'c.rs')
             WHERE id IN (SELECT value FROM snapshot, json_each(snapshot.files))",
            [],
        );
        assert!(damaged.is_ok_and(|blocks| blocks > 0));
    };
    let both = vec!["a.rs".to_owned(), "b.rs".to_owned()];
    let nothing = (Vec::new(), Vec::new());

    assert_eq!(index()?, (both.clone(), Vec::new()));
    damage();
    assert_eq!(index()?, (both, Vec::new()));
    assert_eq!(index()?, nothing);

    damage();
    fs::remove_file(workspace_root.join("a.rs")).map_err(FriggError::Io)?;
    assert_eq!(index()?, (vec!["b.rs".to_owned()], Vec::new()));
    assert_eq!(index()?, nothing);
    let witnesses = || {
        let storage = Storage::new(&db_path);
        let latest = storage.load_latest_manifest_for_repository("repo-001")?;
        let latest = latest.expect("there should be a snapshot").snapshot_id;
        storage.load_path_witness_projections_for_repository_snapshot("repo-001", &latest)
    };
    let intact = witnesses()?;
    assert_eq!(intact.len(), 1, "the deleted file should be gone");

    // Corrupt block lists must trigger repair even without a source edit.
    let conn = rusqlite::Connection::open(&db_path).expect("open index database");
    let damaged = conn.execute("UPDATE retrieval_projection_head SET blocks = '[1'", []);
    assert!(damaged.is_ok_and(|heads| heads > 0));
    assert_eq!(witnesses()?, Vec::new());
    assert_eq!(index()?, nothing);
    assert_eq!(witnesses()?, intact);

    cleanup_workspace(&workspace_root);
    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn switching_branches_back_and_forth_leaves_no_unused_projection_rows() -> FriggResult<()> {
    let db_path = temp_db_path("index-branch-switches");
    let workspace_root = temp_workspace_root("index-branch-switches");
    prepare_workspace(&workspace_root, &[("src/lib.rs", "pub struct Shared;\n")])?;
    let main_only = workspace_root.join("src/ledger.rs");
    let branch_only = workspace_root.join("src/invoice.rs");

    for switch in 0..DEFAULT_RETAINED_MANIFEST_SNAPSHOTS + 4 {
        let (arrives, leaves) = if switch % 2 == 0 {
            (&main_only, &branch_only)
        } else {
            (&branch_only, &main_only)
        };
        if leaves.exists() {
            fs::remove_file(leaves).map_err(FriggError::Io)?;
        }
        // Each checkout carries a new commit, so no switch returns to a stored snapshot.
        fs::write(arrives, format!("pub fn commit_{switch}() {{}}\n")).map_err(FriggError::Io)?;
        index_repository_without_semantic(
            "repo-001",
            &workspace_root,
            &db_path,
            IndexMode::ChangedOnly,
        )?;

        let conn = rusqlite::Connection::open(&db_path).expect("open index database");
        let ids = |sql: &str| {
            conn.prepare(sql)
                .and_then(|mut query| {
                    query
                        .query_map([], |row| row.get(0))?
                        .collect::<rusqlite::Result<Vec<i64>>>()
                })
                .expect("read projection block ids")
        };
        let snapshots = ids("SELECT COUNT(*) FROM snapshot")[0];
        assert_eq!(
            snapshots,
            (switch + 1).min(DEFAULT_RETAINED_MANIFEST_SNAPSHOTS) as i64
        );
        assert_eq!(
            ids("SELECT id FROM row_block ORDER BY id"),
            ids("SELECT block.value
                 FROM retrieval_projection_head AS head, json_each(head.blocks) AS block
                 UNION
                 SELECT block.value FROM snapshot, json_each(snapshot.files) AS block
                 ORDER BY 1"),
            "stored and used rows after switch {switch}"
        );
    }

    cleanup_workspace(&workspace_root);
    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn switching_back_to_a_branch_parses_only_what_is_new_there() -> FriggResult<()> {
    let db_path = temp_db_path("index-switch-back");
    let workspace_root = temp_workspace_root("index-switch-back");
    let part = |number: usize| workspace_root.join(format!("src/Part{number}.php"));
    let write = |file: PathBuf, text: String| fs::write(file, text).map_err(FriggError::Io);
    let write_branch = |name: &str| {
        (0..150).try_for_each(|number| {
            let text = format!("<?php\nclass {name}{number} {{}}\n");
            write(part(number), text)
        })
    };
    prepare_workspace(
        &workspace_root,
        &[(
            "src/Uses.php",
            "<?php\nreturn [Part7::class, Item9::class];\n",
        )],
    )?;
    let index = |step: &str| assert_changed_run_equals_new_index(&workspace_root, &db_path, step);
    let conn = || rusqlite::Connection::open(&db_path).expect("open index database");
    let count = |sql: &str| {
        let count = conn().query_row(sql, [], |row| row.get::<_, i64>(0));
        count.expect("count rows")
    };
    // A higher maximum id distinguishes new inserts from reuse of retained rows.
    let parsed = || count("SELECT max(id) FROM source_facts");
    let stored = || count("SELECT count(*) FROM source_facts");

    write_branch("Part")?;
    index("first branch")?;
    let of_one_branch = stored();
    write_branch("Item")?;
    fs::remove_file(part(3)).map_err(FriggError::Io)?;
    index("second branch")?;
    for edit in 0..DEFAULT_RETAINED_MANIFEST_SNAPSHOTS + 2 {
        write(part(5), format!("<?php\nclass Edit{edit} {{}}\n"))?;
        index("edit on the second branch")?;
    }
    let of_both_branches = stored();

    let parsed_before = parsed();
    write_branch("Part")?;
    write(part(200), "<?php\nclass Part200 {}\n".to_owned())?;
    index("back to the first branch, with a new file")?;
    assert_eq!(parsed(), parsed_before + 1);
    assert_eq!(stored(), of_both_branches + 1);
    write_branch("Item")?;
    write(
        part(5),
        format!(
            "<?php\nclass Edit{} {{}}\n",
            DEFAULT_RETAINED_MANIFEST_SNAPSHOTS + 1
        ),
    )?;
    fs::remove_file(part(3)).map_err(FriggError::Io)?;
    fs::remove_file(part(200)).map_err(FriggError::Io)?;
    index("back to the second branch")?;
    assert_eq!(parsed(), parsed_before + 1);

    // Interrupt a run after retaining the base and changing one current parse result.
    let stopped_run = conn().execute_batch(
        "UPDATE snapshot SET kept_facts = (SELECT json_group_array(facts_id) FROM current_facts)
         WHERE rowid = (SELECT max(rowid) FROM snapshot);
         INSERT INTO source_facts (repository_id, path, content_key, facts)
         SELECT repository_id, path, 'stopped', facts FROM source_facts
         WHERE path = 'src/Part7.php' LIMIT 1;
         UPDATE current_facts SET content_key = 'stopped', facts_id = last_insert_rowid()
         WHERE path = 'src/Part7.php';",
    );
    stopped_run.expect("store a parse result");
    // Shared files make an older retained branch a closer match than the newest snapshot.
    let write_newer_branch = |name: &str| {
        write_branch(name)?;
        match name {
            "Third" => (10..15).try_for_each(|number| {
                write(part(number), format!("<?php\nclass Part{number} {{}}\n"))
            }),
            "Fourth" => write(part(2), "<?php\nclass Third2 {}\n".to_owned()),
            _ => Ok(()),
        }
    };
    for name in ["Third", "Fourth", "Fifth", "Sixth"] {
        write_newer_branch(name)?;
        index(name)?;
        let unused = "SELECT count(*) FROM source_facts WHERE id NOT IN (
                          SELECT facts_id FROM current_facts
                          UNION ALL SELECT value FROM snapshot, json_each(kept_facts)
                      )";
        assert_eq!(count(unused), 0, "{name}");
    }
    // Only the newest branches are kept, and all share the file that uses the classes.
    let of_four_branches = 4 * (of_one_branch - 1);
    assert_eq!(stored(), of_four_branches);
    let parsed_before = parsed();
    write_newer_branch("Fourth")?;
    index("back to a branch between others")?;
    assert_eq!(parsed(), parsed_before);
    assert_eq!(stored(), of_four_branches);

    // Pruning is scoped by repository, not by database.
    let other_root = temp_workspace_root("index-switch-back-other");
    prepare_workspace(&other_root, &[("src/Other.php", "<?php\nclass Other {}\n")])?;
    index_repository_without_semantic("repo-002", &other_root, &db_path, IndexMode::Full)?;
    let kept = count("SELECT count(*) FROM snapshot WHERE kept_facts IS NOT NULL");
    assert_eq!((stored(), kept), (of_four_branches + 1, 3));
    index_repository_without_semantic("repo-001", &workspace_root, &db_path, IndexMode::Full)?;
    assert_eq!(stored(), of_one_branch + 1);
    write_branch("Seventh")?;
    index("another branch after a full index")?;
    assert_eq!(stored(), 2 * of_one_branch);
    Storage::new(&db_path).prune_repository_snapshots("repo-001", 1)?;
    assert_eq!(stored(), of_one_branch + 1);

    cleanup_workspace(&other_root);
    cleanup_workspace(&workspace_root);
    cleanup_db(&db_path);
    Ok(())
}

/// Restoring mtimes reproduces a prior snapshot id. Interrupt the run just after promotion.
#[test]
fn a_stopped_run_leaves_no_finished_rows_of_an_earlier_snapshot() -> FriggResult<()> {
    let db_path = temp_db_path("index-stopped-earlier-snapshot");
    let workspace_root = temp_workspace_root("index-stopped-earlier-snapshot");
    let away = temp_workspace_root("index-stopped-earlier-snapshot-away");
    let part = workspace_root.join("src/part");
    prepare_workspace(
        &workspace_root,
        &[
            ("src/part/thing.rs", "pub fn load_thing() {}\n"),
            ("src/user.rs", "fn user() {\n    load_thing();\n}\n"),
        ],
    )?;
    let index = |step: &str| assert_changed_run_equals_new_index(&workspace_root, &db_path, step);
    let first = index("first run")?;
    for in_between in [Some("fn other() {\n    load_thing();\n}\n"), None] {
        fs::rename(&part, &away).map_err(FriggError::Io)?;
        if let Some(text) = in_between {
            prepare_workspace(&workspace_root, &[("src/part/thing.rs", text)])?;
        }
        index("files in between")?;
        if in_between.is_some() {
            fs::remove_dir_all(&part).map_err(FriggError::Io)?;
        }
        fs::rename(&away, &part).map_err(FriggError::Io)?;

        let storage = Storage::new(&db_path);
        let files = storage.load_manifest_for_snapshot(&first.snapshot_id)?;
        let files = files.expect("the first snapshot should be stored");
        storage.upsert_manifest("repo-001", &first.snapshot_id, &files)?;
        let last = index("run after a stopped one")?;
        assert_eq!(last.snapshot_id, first.snapshot_id);
    }

    cleanup_workspace(&workspace_root);
    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn incremental_roundtrip_changed_only_detects_modified_added_and_deleted_files() -> FriggResult<()>
{
    let db_path = temp_db_path("incremental-changed-db");
    let workspace_root = temp_workspace_root("incremental-changed-workspace");
    prepare_workspace(
        &workspace_root,
        &[
            ("src/main.rs", "fn main() {}\n"),
            // As text these come before the files in `src`, as paths after them.
            ("src-gen/lib.rs", "pub fn generated() {}\n"),
            ("src.rs", "pub fn root() {}\n"),
            ("README.md", "hello\n"),
        ],
    )?;

    let full_summary =
        index_repository_without_semantic("repo-001", &workspace_root, &db_path, IndexMode::Full)?;

    fs::write(workspace_root.join("README.md"), "hello changed\n").map_err(FriggError::Io)?;
    fs::remove_file(workspace_root.join("src/main.rs")).map_err(FriggError::Io)?;
    fs::write(workspace_root.join("src/new.rs"), "pub fn added() {}\n").map_err(FriggError::Io)?;

    let changed_summary = index_repository_without_semantic(
        "repo-001",
        &workspace_root,
        &db_path,
        IndexMode::ChangedOnly,
    )?;

    assert_eq!(changed_summary.files_scanned, 4);
    assert_eq!(changed_summary.files_changed, 2);
    assert_eq!(changed_summary.files_deleted, 1);
    assert_eq!(
        changed_summary.changed_paths,
        vec!["README.md".to_owned(), "src/new.rs".to_owned()]
    );
    assert_eq!(
        changed_summary.deleted_paths,
        vec!["src/main.rs".to_owned()]
    );
    assert_eq!(changed_summary.diagnostics.total_count(), 0);
    assert_ne!(changed_summary.snapshot_id, full_summary.snapshot_id);

    // A renamed file keeps its text, its time and here also its place in the list.
    let renamed = workspace_root.join("src/now.rs");
    fs::rename(workspace_root.join("src/new.rs"), renamed).map_err(FriggError::Io)?;
    let renamed_summary = index_repository_without_semantic(
        "repo-001",
        &workspace_root,
        &db_path,
        IndexMode::ChangedOnly,
    )?;
    assert_eq!(renamed_summary.changed_paths, ["src/now.rs"]);
    assert_eq!(renamed_summary.deleted_paths, ["src/new.rs"]);
    assert_ne!(renamed_summary.snapshot_id, changed_summary.snapshot_id);

    cleanup_workspace(&workspace_root);
    cleanup_db(&db_path);
    Ok(())
}

#[cfg(unix)]
#[test]
fn changed_only_index_sees_a_file_replaced_by_another_of_the_same_size_and_time() -> FriggResult<()>
{
    let db_path = temp_db_path("index-replaced-file");
    let workspace_root = temp_workspace_root("index-replaced-file");
    let (file, next) = (workspace_root.join("a.rs"), workspace_root.join("next.rs"));
    prepare_workspace(&workspace_root, &[("a.rs", "fn one() {}\n")])?;
    let index =
        |mode| index_repository_without_semantic("repo-001", &workspace_root, &db_path, mode);
    let first = index(IndexMode::Full)?;
    fs::write(&next, "fn next() {}\n").map_err(FriggError::Io)?;
    let second = index(IndexMode::ChangedOnly)?;

    // A check time from another snapshot cannot establish freshness for these hashes.
    rusqlite::Connection::open(&db_path)
        .and_then(|index| {
            let times = "SELECT count(files_checked_at) FROM snapshot";
            assert_eq!(index.query_row(times, [], |row| row.get(0)), Ok(2));
            index.execute(
                "UPDATE snapshot SET files_checked_at = 7258118400000000000 WHERE snapshot_id = ?1",
                [&first.snapshot_id],
            )
        })
        .expect("the index should be writable");
    let written_at = fs::metadata(&file).and_then(|metadata| metadata.modified());
    fs::write(&next, "fn two() {}\n").map_err(FriggError::Io)?;
    fs::File::options()
        .write(true)
        .open(&next)
        .and_then(|next| next.set_modified(written_at?))
        .map_err(FriggError::Io)?;
    fs::rename(&next, &file).map_err(FriggError::Io)?;

    let third = index(IndexMode::ChangedOnly)?;
    assert_eq!(third.previous_snapshot_id, Some(second.snapshot_id));
    assert_eq!(third.changed_paths, ["a.rs"]);
    assert_eq!(third.deleted_paths, ["next.rs"]);

    cleanup_workspace(&workspace_root);
    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn index_plan_changed_only_unchanged_workspace_reuses_existing_snapshot() -> FriggResult<()> {
    let db_path = temp_db_path("index-plan-unchanged-db");
    let workspace_root = temp_workspace_root("index-plan-unchanged-workspace");
    prepare_workspace(
        &workspace_root,
        &[("src/main.rs", "fn main() {}\n"), ("README.md", "hello\n")],
    )?;

    let full_summary =
        index_repository_without_semantic("repo-001", &workspace_root, &db_path, IndexMode::Full)?;
    let plan = build_index_plan_for_tests(
        "repo-001",
        &workspace_root,
        &db_path,
        IndexMode::ChangedOnly,
        &SemanticRuntimeConfig::default(),
        &[],
    )?;

    assert_eq!(
        plan.previous_snapshot_id.as_deref(),
        Some(full_summary.snapshot_id.as_str())
    );
    assert_eq!(plan.files_changed, 0);
    assert_eq!(plan.files_deleted, 0);
    assert!(matches!(
        &plan.snapshot_plan,
        super::super::ManifestSnapshotPlan::ReuseExisting { snapshot_id }
            if snapshot_id == &full_summary.snapshot_id
    ));
    assert_eq!(plan.semantic_refresh.mode, SemanticRefreshMode::Disabled);

    cleanup_workspace(&workspace_root);
    cleanup_db(&db_path);
    Ok(())
}
