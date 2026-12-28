//! Regression tests for manifest upsert/load roundtrips, snapshot isolation, and retrieval projection persistence.

use super::support::*;
use crate::context_efficiency::clear_manifest_metadata_cache_for_tests;
use crate::storage::{ProjectionRows, SourceFactsRecord};
use std::collections::{BTreeMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};

#[test]
fn manifest_upsert_and_load_for_snapshot_roundtrip() -> FriggResult<()> {
    let db_path = temp_db_path("manifest-upsert-load-snapshot");
    let storage = Storage::new(&db_path);
    storage.initialize()?;

    storage.upsert_manifest(
        "repo-1",
        "snapshot-001",
        &[
            manifest_entry("src/zeta.rs", "hash-z", 40, Some(400)),
            manifest_entry("src/alpha.rs", "hash-a", 10, Some(100)),
            manifest_entry("src/beta.rs", "hash-b", 20, Some(200)),
        ],
    )?;

    let entries = storage
        .load_manifest_for_snapshot("snapshot-001")?
        .expect("the snapshot should have files");
    assert_eq!(
        entries,
        vec![
            manifest_entry("src/alpha.rs", "hash-a", 10, Some(100)),
            manifest_entry("src/beta.rs", "hash-b", 20, Some(200)),
            manifest_entry("src/zeta.rs", "hash-z", 40, Some(400)),
        ]
    );

    let latest = storage
        .load_latest_manifest_for_repository("repo-1")?
        .expect("expected manifest snapshot for repository");
    assert_eq!(latest.repository_id, "repo-1");
    assert_eq!(latest.snapshot_id, "snapshot-001");
    assert_eq!(latest.entries, entries);

    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn manifest_upsert_replaces_existing_snapshot_rows() -> FriggResult<()> {
    let db_path = temp_db_path("manifest-upsert-replace");
    let storage = Storage::new(&db_path);
    storage.initialize()?;

    storage.upsert_manifest(
        "repo-1",
        "snapshot-001",
        &[
            manifest_entry("src/alpha.rs", "hash-a1", 10, Some(100)),
            manifest_entry("src/beta.rs", "hash-b1", 20, Some(200)),
        ],
    )?;
    storage.upsert_manifest(
        "repo-1",
        "snapshot-001",
        &[
            manifest_entry("src/beta.rs", "hash-b2", 22, Some(220)),
            manifest_entry("src/gamma.rs", "hash-g2", 30, Some(300)),
        ],
    )?;

    let entries = storage
        .load_manifest_for_snapshot("snapshot-001")?
        .expect("the snapshot should have files");
    assert_eq!(
        entries,
        vec![
            manifest_entry("src/beta.rs", "hash-b2", 22, Some(220)),
            manifest_entry("src/gamma.rs", "hash-g2", 30, Some(300)),
        ]
    );

    cleanup_db(&db_path);
    Ok(())
}

/// An index run compares the files on disk with the stored ones, so a wrong list would hide edits.
#[test]
fn a_damaged_file_list_counts_as_missing_until_it_is_stored_again() -> FriggResult<()> {
    let db_path = temp_db_path("manifest-damaged-list");
    let storage = Storage::new(&db_path);
    storage.initialize()?;
    let files = |edited: Option<usize>| {
        let file = |file| {
            let size = if edited == Some(file) { 2 } else { 1 };
            manifest_entry(&format!("src/file_{file:04}.rs"), "hash", size, Some(100))
        };
        (0..1_000).map(file).collect::<Vec<_>>()
    };
    let (first, second) = (files(None), files(Some(999)));
    let store = || {
        storage.upsert_manifest("repo-1", "snapshot-001", &first)?;
        storage.upsert_manifest("repo-1", "snapshot-002", &second)
    };
    let load = || {
        let latest = storage.load_latest_manifest_for_repository("repo-1")?;
        let first = storage.load_manifest_for_snapshot("snapshot-001")?;
        let second = storage.load_manifest_for_snapshot("snapshot-002")?;
        assert_eq!(latest.map(|latest| latest.entries), second);
        FriggResult::Ok((first, second))
    };
    let conn = open_test_connection(&db_path)?;
    let intact = (Some(first.clone()), Some(second.clone()));

    storage.upsert_manifest("repo-1", "snapshot-001", &first)?;
    let blocks = count_rows(&conn, "row_block")?;
    assert!(blocks > 5, "files should be cut into several blocks");
    store()?;
    assert_eq!(count_rows(&conn, "row_block")?, blocks + 1);
    assert_eq!(load()?, intact);

    // Both snapshots share the first block.
    let block = |position: usize| {
        format!("(SELECT json_extract(files, '$[{position}]') FROM snapshot LIMIT 1)")
    };
    let first_block = |change: &str| format!("{change} WHERE id = {}", block(0));
    for damage in [
        first_block("DELETE FROM row_block"),
        // These are files too, only other ones.
        first_block("UPDATE row_block SET rows = replace(rows, ',1,', ',7,')"),
        first_block(&format!(
            "UPDATE row_block SET rows = (SELECT rows FROM row_block WHERE id = {})",
            block(1)
        )),
        first_block("UPDATE row_block SET rows = '[]'"),
        first_block("UPDATE row_block SET rows = CAST(x'5bff' AS TEXT)"),
        "UPDATE snapshot SET files = json_remove(files, '$[0]')".to_owned(),
        "UPDATE snapshot SET files = substr(files, 2)".to_owned(),
        "UPDATE snapshot SET files = json_extract(files, '$[0]')".to_owned(),
        "UPDATE snapshot SET files = json_object('id', json_extract(files, '$[0]'))".to_owned(),
    ] {
        let changed = conn.execute(&damage, []);
        assert!(changed.is_ok_and(|rows| rows > 0), "{damage}");
        assert_eq!(load()?, (None, None), "{damage}");
        // An index run also deletes old snapshots, and the blocks that nobody lists.
        storage.upsert_manifest("repo-1", "snapshot-000", &[])?;
        storage.delete_snapshot("snapshot-000")?;
        store()?;
        assert_eq!(load()?, intact, "{damage}");
    }

    cleanup_db(&db_path);
    Ok(())
}

/// Without rows a search builds them from the files. With wrong ones its answer would be wrong.
#[test]
fn damaged_projection_rows_count_as_missing_until_they_are_stored_again() -> FriggResult<()> {
    let db_path = temp_db_path("projection-damaged-rows");
    let storage = Storage::new(&db_path);
    storage.initialize()?;
    let relations = (0..1_000)
        .map(|file| PathRelationProjection {
            src_path: format!("src/file_{file:04}.rs"),
            dst_path: "src/lib.rs".to_owned(),
            relation_kind: "calls".to_owned(),
            evidence_source: "ast".to_owned(),
            src_symbol_id: None,
            dst_symbol_id: None,
            src_family_bits: 0,
            dst_family_bits: 0,
            shared_terms: Vec::new(),
            score_hint: 18,
        })
        .collect::<Vec<_>>();
    let store = |snapshot_id: &str| {
        storage.upsert_manifest("repo-1", snapshot_id, &[])?;
        storage.replace_retrieval_projection_bundle_for_repository_snapshot(
            "repo-1",
            snapshot_id,
            RetrievalProjectionBundle {
                heads: vec![RetrievalProjectionHeadRecord {
                    family: "path_relation".to_owned(),
                    heuristic_version: 1,
                    input_modes: vec!["path".to_owned()],
                    row_count: relations.len(),
                }],
                path_relations: relations.clone(),
                ..Default::default()
            },
        )
    };
    let load = || {
        let rows = storage.load_projection_family(
            "repo-1",
            "snapshot-001",
            1,
            &ProjectionRows::default(),
            Ok::<Vec<PathRelationProjection>, _>,
        )?;
        let rows = rows.map(|rows| rows.iter().cloned().collect::<Vec<_>>());
        let from_content = storage.load_path_relations_from_content("repo-1", "snapshot-001")?;
        assert_eq!(rows, from_content);
        FriggResult::Ok(rows)
    };
    let is_stale = || {
        let families = [("path_relation", 1)];
        let stale = storage
            .stale_or_missing_retrieval_projection_families_for_repository_snapshot(
                "repo-1",
                "snapshot-001",
                &families,
                "",
            )?;
        FriggResult::Ok(!stale.is_empty())
    };
    let conn = open_test_connection(&db_path)?;
    store("snapshot-001")?;
    assert_eq!((load()?.as_ref(), is_stale()?), (Some(&relations), false));

    let block = "(SELECT json_extract(blocks, '$[1]') FROM retrieval_projection_head LIMIT 1)";
    let list = |blocks: &str| format!("UPDATE retrieval_projection_head SET blocks = {blocks}");
    let text = |rows: &str| format!("UPDATE row_block SET rows = {rows} WHERE id = {block}");
    for (damage, damages_list) in [
        (list("substr(blocks, 2)"), true),
        (list("CAST(x'5bff5d' AS TEXT)"), true),
        (list("json_remove(blocks, '$[0]')"), true),
        (
            list("json_set(blocks, '$[1]', json_extract(blocks, '$[0]'))"),
            true,
        ),
        (list("json_extract(blocks, '$[0]')"), true),
        (
            list("json_object('id', json_extract(blocks, '$[0]'))"),
            true,
        ),
        (format!("DELETE FROM row_block WHERE id = {block}"), true),
        // The next index run after an edit notices these, because it compares every text it stores.
        (text("replace(rows, ',18]', ',19]')"), false),
        (text("CAST(x'5bff' AS TEXT)"), false),
    ] {
        let changed = conn.execute(&damage, []);
        assert!(changed.is_ok_and(|rows| rows > 0), "{damage}");
        assert_eq!((load()?, is_stale()?), (None, damages_list), "{damage}");
        store(if damages_list {
            "snapshot-001"
        } else {
            "snapshot-002"
        })?;
        if !damages_list {
            storage.delete_snapshot("snapshot-002")?;
        }
        assert_eq!(
            (load()?.as_ref(), is_stale()?),
            (Some(&relations), false),
            "{damage}"
        );
    }

    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn manifest_load_latest_for_repository_prefers_newer_snapshot() -> FriggResult<()> {
    let db_path = temp_db_path("manifest-load-latest");
    let storage = Storage::new(&db_path);
    storage.initialize()?;

    storage.upsert_manifest(
        "repo-1",
        "snapshot-001",
        &[manifest_entry("src/alpha.rs", "hash-a1", 10, Some(100))],
    )?;
    storage.upsert_manifest(
        "repo-1",
        "snapshot-002",
        &[manifest_entry("src/alpha.rs", "hash-a2", 11, Some(110))],
    )?;

    let latest = storage
        .load_latest_manifest_for_repository("repo-1")?
        .expect("expected latest manifest snapshot");
    assert_eq!(latest.snapshot_id, "snapshot-002");
    assert_eq!(
        latest.entries,
        vec![manifest_entry("src/alpha.rs", "hash-a2", 11, Some(110))]
    );
    assert!(
        storage
            .load_latest_manifest_for_repository("repo-missing")?
            .is_none(),
        "expected missing repository lookup to return None"
    );

    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn context_efficiency_manifest_summary_uses_latest_manifest_metadata() -> FriggResult<()> {
    clear_manifest_metadata_cache_for_tests();
    let db_path = temp_db_path("context-efficiency-manifest-summary");
    let storage = Storage::new(&db_path);
    storage.initialize()?;

    storage.upsert_manifest(
        "repo-1",
        "snapshot-001",
        &[manifest_entry("src/old.rs", "hash-old", 1, Some(10))],
    )?;
    storage.upsert_manifest(
        "repo-1",
        "snapshot-002",
        &[
            manifest_entry("src/a.rs", "hash-a", 10, Some(300)),
            manifest_entry("src/b.rs", "hash-b", 25, Some(100)),
            manifest_entry("README.md", "hash-readme", 5, None),
        ],
    )?;

    let summary = storage
        .load_latest_context_efficiency_manifest_summary_for_repository("repo-1")?
        .expect("expected latest context-efficiency manifest summary");

    assert_eq!(summary.repository_id, "repo-1");
    assert_eq!(summary.snapshot_id, "snapshot-002");
    assert_eq!(summary.indexed_readable_files, 3);
    assert_eq!(summary.indexed_readable_bytes, 40);
    assert_eq!(summary.min_mtime_ns, Some(100));
    assert_eq!(summary.max_mtime_ns, Some(300));
    assert_eq!(
        summary.returned_unique_file_bytes(["src/a.rs", "src/a.rs", "README.md"]),
        15
    );

    cleanup_db(&db_path);
    clear_manifest_metadata_cache_for_tests();
    Ok(())
}

#[test]
fn context_efficiency_manifest_summary_cache_invalidates_by_latest_snapshot_id() -> FriggResult<()>
{
    clear_manifest_metadata_cache_for_tests();
    let db_path = temp_db_path("context-efficiency-manifest-cache-snapshot");
    let storage = Storage::new(&db_path);
    storage.initialize()?;

    storage.upsert_manifest(
        "repo-1",
        "snapshot-001",
        &[manifest_entry("src/a.rs", "hash-a1", 10, Some(100))],
    )?;
    let first = storage
        .load_latest_context_efficiency_manifest_summary_for_repository("repo-1")?
        .expect("expected first manifest summary");
    assert_eq!(first.snapshot_id, "snapshot-001");
    assert_eq!(first.indexed_readable_bytes, 10);

    storage.upsert_manifest(
        "repo-1",
        "snapshot-002",
        &[
            manifest_entry("src/a.rs", "hash-a2", 11, Some(110)),
            manifest_entry("src/b.rs", "hash-b2", 22, Some(220)),
        ],
    )?;
    let second = storage
        .load_latest_context_efficiency_manifest_summary_for_repository("repo-1")?
        .expect("expected second manifest summary");

    assert_eq!(second.snapshot_id, "snapshot-002");
    assert_eq!(second.indexed_readable_files, 2);
    assert_eq!(second.indexed_readable_bytes, 33);

    cleanup_db(&db_path);
    clear_manifest_metadata_cache_for_tests();
    Ok(())
}

#[test]
fn manifest_load_latest_for_repository_ignores_non_manifest_rows() -> FriggResult<()> {
    let db_path = temp_db_path("manifest-load-latest-ignores-non-manifest");
    let storage = Storage::new(&db_path);
    storage.initialize()?;

    storage.upsert_manifest(
        "repo-1",
        "snapshot-manifest-old",
        &[manifest_entry("src/alpha.rs", "hash-a1", 10, Some(100))],
    )?;
    let conn = open_test_connection(&db_path)?;
    conn.execute(
        "INSERT INTO snapshot (snapshot_id, repository_id, kind, revision, created_at) VALUES ('snapshot-semantic-latest', 'repo-1', 'semantic', NULL, '2099-01-01T00:00:00Z')",
        [],
    )
    .map_err(|err| {
        FriggError::Internal(format!(
            "failed to seed semantic snapshot for mixed-kind lookup test: {err}"
        ))
    })?;

    let latest = storage
        .load_latest_manifest_for_repository("repo-1")?
        .expect("expected latest manifest snapshot");
    assert_eq!(latest.snapshot_id, "snapshot-manifest-old");

    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn manifest_load_latest_for_repository_breaks_timestamp_ties_by_insertion_order() -> FriggResult<()>
{
    let db_path = temp_db_path("manifest-load-latest-tie-break");
    let storage = Storage::new(&db_path);
    storage.initialize()?;

    for (snapshot_id, entry) in [
        (
            "snapshot-001",
            manifest_entry("src/alpha.rs", "hash-a1", 10, Some(100)),
        ),
        (
            "snapshot-002",
            manifest_entry("src/alpha.rs", "hash-a2", 11, Some(110)),
        ),
    ] {
        storage.upsert_manifest("repo-1", snapshot_id, &[entry])?;
    }
    open_test_connection(&db_path)?
        .execute(
            "UPDATE snapshot SET created_at = '2026-03-05T00:00:00.000Z'",
            [],
        )
        .map_err(|err| FriggError::Internal(format!("failed to tie the snapshots: {err}")))?;

    let latest = storage
        .load_latest_manifest_for_repository("repo-1")?
        .expect("expected latest manifest snapshot");
    assert_eq!(latest.snapshot_id, "snapshot-002");
    assert_eq!(
        latest.entries,
        vec![manifest_entry("src/alpha.rs", "hash-a2", 11, Some(110))]
    );

    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn manifest_upsert_creates_stub_repository_row_to_match_fk_schema() -> FriggResult<()> {
    let db_path = temp_db_path("manifest-upsert-seeds-repository");
    let storage = Storage::new(&db_path);
    storage.initialize()?;

    storage.upsert_manifest(
        "repo-orphan",
        "snapshot-001",
        &[manifest_entry("src/main.rs", "hash-main", 10, Some(100))],
    )?;

    let conn = open_test_connection(&db_path)?;
    let repository_rows: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM repository WHERE repository_id = 'repo-orphan'",
            [],
            |row| row.get(0),
        )
        .map_err(|err| {
            FriggError::Internal(format!(
                "failed to count repository rows for manifest-upsert seed assertion: {err}"
            ))
        })?;
    assert_eq!(repository_rows, 1);

    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn manifest_latest_load_prefers_manifest_kind_when_non_manifest_rows_are_present() -> FriggResult<()>
{
    let db_path = temp_db_path("manifest-latest-manifest-kind-only");
    let storage = Storage::new(&db_path);
    storage.initialize()?;

    storage.upsert_manifest(
        "repo-1",
        "snapshot-manifest-old",
        &[manifest_entry("src/main.rs", "hash-old", 10, Some(100))],
    )?;

    let conn = open_test_connection(&db_path)?;
    conn.execute(
        "INSERT INTO snapshot (snapshot_id, repository_id, kind, revision, created_at) VALUES ('snapshot-non-manifest', 'repo-1', 'semantic', NULL, '2026-03-12T00:00:00Z')",
        [],
    )
    .map_err(|err| FriggError::Internal(format!("failed to seed non-manifest snapshot for test: {err}")))?;
    let latest = storage
        .load_latest_manifest_for_repository("repo-1")?
        .expect("expected manifest latest snapshot");
    assert_eq!(latest.snapshot_id, "snapshot-manifest-old");

    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn retrieval_projection_bundle_replace_and_load_roundtrip() -> FriggResult<()> {
    let db_path = temp_db_path("retrieval-projection-bundle-roundtrip");
    let storage = Storage::new(&db_path);
    storage.initialize()?;
    storage.upsert_manifest(
        "repo-1",
        "snapshot-001",
        &[
            manifest_entry("src/main.rs", "hash-main", 10, Some(100)),
            manifest_entry("Cargo.toml", "hash-cargo", 10, Some(100)),
        ],
    )?;

    let path_relation = |dst_path: &str, evidence_source: &str, dst_symbol_id: Option<&str>| {
        PathRelationProjection {
            src_path: "src/main.rs".to_owned(),
            dst_path: dst_path.to_owned(),
            relation_kind: "refers_to".to_owned(),
            evidence_source: evidence_source.to_owned(),
            src_symbol_id: None,
            dst_symbol_id: dst_symbol_id.map(str::to_owned),
            src_family_bits: 1,
            dst_family_bits: 4,
            shared_terms: vec!["main".to_owned()],
            score_hint: 110,
        }
    };
    // Rows that differ only in evidence or symbols are distinct, and their order is significant.
    let path_relations = vec![
        path_relation("src/zeta.rs", "ast", Some("zeta-2")),
        path_relation("src/zeta.rs", "ast", Some("zeta-1")),
        path_relation("src/zeta.rs", "scip", Some("zeta-1")),
        path_relation("Cargo.toml", "path", None),
    ];

    let test_subject = |test_path: &str, subject_path: &str| {
        test_subject_projection_record(
            "repo-1",
            "snapshot-001",
            test_path,
            subject_path,
            r#"["service"]"#,
            19,
        )
    };

    let bundle = RetrievalProjectionBundle {
        scip_key: String::new(),
        heads: vec![
            RetrievalProjectionHeadRecord {
                family: "path_witness".to_owned(),
                heuristic_version: 1,
                input_modes: vec!["path".to_owned()],
                row_count: 1,
            },
            RetrievalProjectionHeadRecord {
                family: "test_subject".to_owned(),
                heuristic_version: 1,
                input_modes: vec!["path".to_owned()],
                row_count: 2,
            },
            RetrievalProjectionHeadRecord {
                family: "entrypoint_surface".to_owned(),
                heuristic_version: 1,
                input_modes: vec!["path".to_owned()],
                row_count: 1,
            },
            RetrievalProjectionHeadRecord {
                family: "path_relation".to_owned(),
                heuristic_version: 1,
                input_modes: vec!["path".to_owned()],
                row_count: path_relations.len(),
            },
            RetrievalProjectionHeadRecord {
                family: "subtree_coverage".to_owned(),
                heuristic_version: 1,
                input_modes: vec!["path".to_owned()],
                row_count: 1,
            },
            RetrievalProjectionHeadRecord {
                family: "path_surface_term".to_owned(),
                heuristic_version: 1,
                input_modes: vec!["path".to_owned()],
                row_count: 1,
            },
            RetrievalProjectionHeadRecord {
                family: "path_anchor_sketch".to_owned(),
                heuristic_version: 1,
                input_modes: vec!["path".to_owned()],
                row_count: 1,
            },
        ],
        path_witness: vec![path_witness_projection_record(
            "repo-1",
            "snapshot-001",
            "src/main.rs",
            "runtime",
            "runtime",
            r#"["src","main","rs"]"#,
            0b1,
        )],
        test_subject: vec![
            test_subject("tests/unit/user_service_test.rs", "src/user_service.rs"),
            test_subject("tests/integration/auth_spec.py", "src/auth.py"),
        ],
        entrypoint_surface: vec![entrypoint_surface_projection_record(
            "repo-1",
            "snapshot-001",
            ".github/workflows/ci.yml",
            "project",
            "project",
            r#"["ci","workflow"]"#,
            r#"["automation","workflow"]"#,
        )],
        path_relations: path_relations.clone(),
        subtree_coverage: vec![SubtreeCoverageProjection {
            subtree_root: "src".to_owned(),
            family: "runtime".to_owned(),
            path_count: 1,
            exemplar_path: "src/main.rs".to_owned(),
            exemplar_score_hint: 24,
        }],
        path_surface_terms: vec![PathSurfaceTermProjection {
            path: "src/main.rs".to_owned(),
            term_weights: BTreeMap::from([("main".to_owned(), 4), ("entrypoint".to_owned(), 2)]),
            exact_terms: vec!["main".to_owned(), "entrypoint".to_owned()],
        }],
        path_anchor_sketches: vec![PathAnchorSketchProjection {
            path: "src/main.rs".to_owned(),
            anchor_rank: 0,
            line: 1,
            anchor_kind: "line_excerpt".to_owned(),
            excerpt: "fn main() {}".to_owned(),
            terms: vec!["main".to_owned()],
            score_hint: 18,
        }],
    };

    storage.replace_retrieval_projection_bundle_for_repository_snapshot(
        "repo-1",
        "snapshot-001",
        bundle.clone(),
    )?;

    let head = storage
        .load_retrieval_projection_head_for_repository_snapshot_family(
            "repo-1",
            "snapshot-001",
            "path_relation",
        )?
        .expect("expected path relation head");
    assert_eq!(head.row_count, path_relations.len());
    assert_eq!(head.input_modes, vec!["path".to_owned()]);
    assert_eq!(
        storage.load_path_relation_projections_for_repository_snapshot("repo-1", "snapshot-001")?,
        path_relations
    );
    assert_eq!(
        storage.load_path_witness_projections_for_repository_snapshot("repo-1", "snapshot-001")?,
        bundle.path_witness
    );
    assert_eq!(
        storage.load_test_subject_projections_for_repository_snapshot("repo-1", "snapshot-001")?,
        vec![
            test_subject("tests/integration/auth_spec.py", "src/auth.py"),
            test_subject("tests/unit/user_service_test.rs", "src/user_service.rs"),
        ]
    );
    assert_eq!(
        storage.load_entrypoint_surface_projections_for_repository_snapshot(
            "repo-1",
            "snapshot-001"
        )?,
        bundle.entrypoint_surface
    );
    assert_eq!(
        storage
            .load_subtree_coverage_projections_for_repository_snapshot("repo-1", "snapshot-001")?,
        bundle.subtree_coverage
    );
    assert_eq!(
        storage
            .load_path_surface_term_projections_for_repository_snapshot("repo-1", "snapshot-001")?,
        bundle.path_surface_terms
    );
    assert_eq!(
        storage.load_path_anchor_sketch_projections_for_repository_snapshot(
            "repo-1",
            "snapshot-001"
        )?,
        bundle.path_anchor_sketches
    );

    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn delete_snapshot_removes_retrieval_projection_bundle_rows() -> FriggResult<()> {
    let db_path = temp_db_path("retrieval-projection-bundle-delete-snapshot");
    let storage = Storage::new(&db_path);
    storage.initialize()?;
    storage.upsert_manifest(
        "repo-1",
        "snapshot-001",
        &[manifest_entry("src/main.rs", "hash-main", 10, Some(100))],
    )?;
    storage.replace_retrieval_projection_bundle_for_repository_snapshot(
        "repo-1",
        "snapshot-001",
        RetrievalProjectionBundle {
            scip_key: String::new(),
            heads: vec![RetrievalProjectionHeadRecord {
                family: "path_anchor_sketch".to_owned(),
                heuristic_version: 1,
                input_modes: vec!["path".to_owned()],
                row_count: 1,
            }],
            path_witness: Vec::new(),
            test_subject: Vec::new(),
            entrypoint_surface: Vec::new(),
            path_relations: vec![PathRelationProjection {
                src_path: "src/main.rs".to_owned(),
                dst_path: "src/main.rs".to_owned(),
                relation_kind: "companion_surface".to_owned(),
                evidence_source: "path".to_owned(),
                src_symbol_id: None,
                dst_symbol_id: None,
                src_family_bits: 1,
                dst_family_bits: 1,
                shared_terms: vec!["main".to_owned()],
                score_hint: 80,
            }],
            subtree_coverage: vec![SubtreeCoverageProjection {
                subtree_root: "src".to_owned(),
                family: "runtime".to_owned(),
                path_count: 1,
                exemplar_path: "src/main.rs".to_owned(),
                exemplar_score_hint: 10,
            }],
            path_surface_terms: vec![PathSurfaceTermProjection {
                path: "src/main.rs".to_owned(),
                term_weights: BTreeMap::from([("main".to_owned(), 4)]),
                exact_terms: vec!["main".to_owned()],
            }],
            path_anchor_sketches: vec![PathAnchorSketchProjection {
                path: "src/main.rs".to_owned(),
                anchor_rank: 0,
                line: 1,
                anchor_kind: "line_excerpt".to_owned(),
                excerpt: "fn main() {}".to_owned(),
                terms: vec!["main".to_owned()],
                score_hint: 18,
            }],
        },
    )?;

    storage.delete_snapshot("snapshot-001")?;

    assert!(
        storage
            .load_retrieval_projection_head_for_repository_snapshot_family(
                "repo-1",
                "snapshot-001",
                "path_anchor_sketch",
            )?
            .is_none()
    );
    assert!(
        storage
            .load_path_relation_projections_for_repository_snapshot("repo-1", "snapshot-001")?
            .is_empty()
    );
    assert!(
        storage
            .load_subtree_coverage_projections_for_repository_snapshot("repo-1", "snapshot-001")?
            .is_empty()
    );
    assert!(
        storage
            .load_path_surface_term_projections_for_repository_snapshot("repo-1", "snapshot-001",)?
            .is_empty()
    );
    assert!(
        storage
            .load_path_anchor_sketch_projections_for_repository_snapshot("repo-1", "snapshot-001",)?
            .is_empty()
    );

    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn projections_are_not_rebuilt_for_a_superseded_snapshot() -> FriggResult<()> {
    let db_path = temp_db_path("retrieval-projection-superseded-snapshot");
    let storage = Storage::new(&db_path);
    storage.initialize()?;
    let files = [manifest_entry("src/main.rs", "hash-main", 10, Some(100))];
    storage.upsert_manifest("repo-1", "snapshot-001", &files)?;
    let mut session = storage.open_session()?;
    // Another process stores a newer snapshot while this session builds rows for the first one.
    storage.upsert_manifest("repo-1", "snapshot-002", &files)?;

    let head = RetrievalProjectionHeadRecord {
        family: "path_relation".to_owned(),
        heuristic_version: 1,
        input_modes: vec!["scip".to_owned()],
        row_count: 0,
    };
    for (snapshot_id, written) in [("snapshot-001", false), ("snapshot-002", true)] {
        let bundle = RetrievalProjectionBundle {
            heads: vec![head.clone()],
            ..Default::default()
        };
        assert_eq!(
            session.replace_retrieval_projection_bundle_if_latest_snapshot(
                "repo-1",
                snapshot_id,
                bundle,
            )?,
            written
        );
        let stored = storage.load_retrieval_projection_head_for_repository_snapshot_family(
            "repo-1",
            snapshot_id,
            "path_relation",
        )?;
        assert_eq!(stored.is_some(), written, "{snapshot_id}");
    }

    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn stale_or_missing_retrieval_projection_families_flags_version_mismatch() -> FriggResult<()> {
    let db_path = temp_db_path("retrieval-projection-stale-version");
    let storage = Storage::new(&db_path);
    storage.initialize()?;
    storage.upsert_manifest(
        "repo-1",
        "snapshot-001",
        &[manifest_entry("src/main.rs", "hash-main", 10, Some(100))],
    )?;
    storage.replace_retrieval_projection_bundle_for_repository_snapshot(
        "repo-1",
        "snapshot-001",
        RetrievalProjectionBundle {
            scip_key: String::new(),
            heads: vec![RetrievalProjectionHeadRecord {
                family: "path_anchor_sketch".to_owned(),
                heuristic_version: 1,
                input_modes: vec!["path".to_owned()],
                row_count: 1,
            }],
            path_witness: Vec::new(),
            test_subject: Vec::new(),
            entrypoint_surface: Vec::new(),
            path_relations: Vec::new(),
            subtree_coverage: Vec::new(),
            path_surface_terms: Vec::new(),
            path_anchor_sketches: vec![PathAnchorSketchProjection {
                path: "src/main.rs".to_owned(),
                anchor_rank: 0,
                line: 1,
                anchor_kind: "line_excerpt".to_owned(),
                excerpt: "fn main() {}".to_owned(),
                terms: vec!["main".to_owned()],
                score_hint: 18,
            }],
        },
    )?;

    assert!(
        storage
            .stale_or_missing_retrieval_projection_families_for_repository_snapshot(
                "repo-1",
                "snapshot-001",
                &[("path_anchor_sketch", 1)],
                "",
            )?
            .is_empty()
    );
    assert_eq!(
        storage.stale_or_missing_retrieval_projection_families_for_repository_snapshot(
            "repo-1",
            "snapshot-001",
            &[("path_anchor_sketch", 2)],
            "",
        )?,
        vec!["path_anchor_sketch".to_owned()]
    );
    assert_eq!(
        storage.stale_or_missing_retrieval_projection_families_for_repository_snapshot(
            "repo-1",
            "snapshot-001",
            &[("path_anchor_sketch", 1)],
            "other-scip-files",
        )?,
        vec!["path_anchor_sketch".to_owned()]
    );
    let current_path_anchor_version = crate::searcher::required_retrieval_projection_versions()
        .into_iter()
        .filter(|(family, _)| *family == "path_anchor_sketch")
        .collect::<Vec<_>>();
    assert_eq!(
        storage.stale_or_missing_retrieval_projection_families_for_repository_snapshot(
            "repo-1",
            "snapshot-001",
            &current_path_anchor_version,
            "",
        )?,
        vec!["path_anchor_sketch".to_owned()]
    );
    assert_eq!(
        storage.stale_or_missing_retrieval_projection_families_for_repository_snapshot(
            "repo-1",
            "snapshot-001",
            &[("path_witness", 1)],
            "",
        )?,
        vec!["path_witness".to_owned()]
    );

    for (version, searchable) in [(1, Some("snapshot-001")), (2, None)] {
        assert_eq!(
            storage
                .load_newest_searchable_snapshot_id("repo-1", &[("path_anchor_sketch", version)])?
                .as_deref(),
            searchable
        );
    }

    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn snapshots_share_projection_blocks_until_the_last_one_is_deleted() -> FriggResult<()> {
    let db_path = temp_db_path("projection-blocks-shared");
    let storage = Storage::new(&db_path);
    storage.initialize()?;
    let sketches = |edited: Option<usize>| {
        (0..2_000)
            .map(|file| PathAnchorSketchProjection {
                path: format!("src/file_{file:04}.rs"),
                anchor_rank: 0,
                line: if edited == Some(file) { 2 } else { 1 },
                anchor_kind: "line_excerpt".to_owned(),
                excerpt: format!("fn file_{file}() {{}}"),
                terms: vec!["file".to_owned()],
                score_hint: 18,
            })
            .collect::<Vec<_>>()
    };
    let store = |snapshot_id: &str, rows: &[PathAnchorSketchProjection]| {
        storage.upsert_manifest("repo-1", snapshot_id, &[])?;
        storage.replace_retrieval_projection_bundle_for_repository_snapshot(
            "repo-1",
            snapshot_id,
            RetrievalProjectionBundle {
                heads: vec![RetrievalProjectionHeadRecord {
                    family: "path_anchor_sketch".to_owned(),
                    heuristic_version: 1,
                    input_modes: vec!["path".to_owned()],
                    row_count: rows.len(),
                }],
                path_anchor_sketches: rows.to_vec(),
                ..Default::default()
            },
        )
    };
    let load = |snapshot_id: &str| {
        storage.load_path_anchor_sketch_projections_for_repository_snapshot("repo-1", snapshot_id)
    };
    let blocks = || count_rows(&open_test_connection(&db_path)?, "row_block");

    let (first, second) = (sketches(None), sketches(Some(1_234)));
    store("snapshot-001", &first)?;
    let first_blocks = blocks()?;
    assert!(first_blocks > 5, "rows should be cut into several blocks");
    store("snapshot-002", &second)?;
    assert_eq!(blocks()?, first_blocks + 1);
    assert_eq!(load("snapshot-001")?, first);
    assert_eq!(load("snapshot-002")?, second);

    // Whoever holds the rows of one snapshot reads only the changed block of the next one.
    let decoded_blocks = AtomicUsize::new(0);
    let load_after = |earlier: &ProjectionRows<_>, snapshot_id: &str| {
        let decode = |rows: Vec<PathAnchorSketchProjection>| {
            decoded_blocks.fetch_add(1, Ordering::Relaxed);
            Ok(rows)
        };
        storage.load_projection_family("repo-1", snapshot_id, 1, earlier, decode)
    };
    let first_rows = load_after(&ProjectionRows::default(), "snapshot-001")?.expect("first rows");
    assert_eq!(
        decoded_blocks.swap(0, Ordering::Relaxed) as i64,
        first_blocks
    );
    let second_rows = load_after(&first_rows, "snapshot-002")?.expect("second rows");
    assert_eq!(decoded_blocks.load(Ordering::Relaxed), 1);
    assert!(second_rows.iter().eq(&second));
    assert!((0..second.len()).all(|row| second_rows[row] == second[row]));

    storage.delete_snapshot("snapshot-001")?;
    assert_eq!(blocks()?, first_blocks);
    assert_eq!(load("snapshot-002")?, second);

    // Rows can be rebuilt under the same snapshot.
    store("snapshot-002", &first)?;
    assert_eq!(blocks()?, first_blocks);
    assert_eq!(load("snapshot-002")?, first);

    storage.delete_snapshot("snapshot-002")?;
    assert_eq!(blocks()?, 0);

    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn parse_results_can_be_read_while_an_index_run_stores_the_rest() -> FriggResult<()> {
    let db_path = temp_db_path("source-facts-batches");
    let storage = Storage::new(&db_path);
    storage.initialize()?;
    let record = |path: &str, content_key: &str| SourceFactsRecord {
        path: path.to_owned(),
        content_key: content_key.to_owned(),
        facts: Vec::new(),
    };
    let stored = || -> FriggResult<Vec<(String, String)>> {
        let mut rows = Storage::new(&db_path)
            .open_session()?
            .load_source_facts("repo-001", |_| true)?
            .into_iter()
            .map(|row| (row.path, row.content_key))
            .collect::<Vec<_>>();
        rows.sort();
        Ok(rows)
    };
    let expect_rows = |step: &str, expected: &[(&str, &str)]| {
        let expected = expected
            .iter()
            .map(|(path, key)| ((*path).to_owned(), (*key).to_owned()))
            .collect::<Vec<_>>();
        assert_eq!(stored().expect("read stored facts"), expected, "{step}");
    };

    let mut session = storage.open_session()?;
    session.upsert_repository("repo-001", Path::new("/repo"), "repo")?;
    let first_run = ["a.rs", "b.rs", "removed.rs"].map(|path| record(path, "old"));
    session.update_source_facts("repo-001", HashSet::new(), [first_run.to_vec()])?;

    let old_rows = [("a.rs", "old"), ("b.rs", "old"), ("removed.rs", "old")];
    let after_first_batch = [("a.rs", "new"), ("b.rs", "old"), ("removed.rs", "old")];
    let batches = ["a.rs", "b.rs"].into_iter().map(|path| {
        // The run asks for a batch once the one before it is stored.
        match path {
            "a.rs" => expect_rows("before the first batch", &old_rows),
            _ => expect_rows("after the first batch", &after_first_batch),
        }
        vec![record(path, "new")]
    });
    let outdated = first_run.iter().map(|row| row.path.clone()).collect();
    session.update_source_facts("repo-001", outdated, batches)?;
    expect_rows("after the run", &[("a.rs", "new"), ("b.rs", "new")]);

    let _ = fs::remove_file(&db_path);
    Ok(())
}
