//! Regression tests for path-witness overlay projection seeding, family bits, and test-subject heuristic versioning.

use super::super::path_witness_search::{PathWitnessCandidate, path_witness_candidate_order};
use super::*;
use crate::searcher::RepositoryCandidateUniverse;
use crate::searcher::TEST_SUBJECT_PROJECTION_HEURISTIC_VERSION;
use crate::searcher::build_path_witness_projection_records_from_paths;
use crate::searcher::path_witness_projection::family_bits_for_projection;
use crate::searcher::policy;

fn base_path_witness_seed_paths(
    repository: &RepositoryCandidateUniverse,
    intent: &HybridRankingIntent,
    query_context: &HybridPathWitnessQueryContext,
    lexical_limit: usize,
) -> Vec<String> {
    let per_repository_limit = lexical_limit.saturating_div(2).saturating_add(4).max(10);
    let mut scored = repository
        .candidates
        .iter()
        .filter_map(|candidate| {
            let score =
                hybrid_path_witness_recall_score(&candidate.relative_path, intent, query_context)?;
            Some((
                score,
                candidate.relative_path.clone(),
                candidate.absolute_path.clone(),
            ))
        })
        .collect::<Vec<_>>();
    scored.sort_by(|left, right| {
        right
            .0
            .total_cmp(&left.0)
            .then_with(|| left.1.cmp(&right.1))
            .then_with(|| left.2.cmp(&right.2))
    });
    scored
        .into_iter()
        .take(per_repository_limit)
        .map(|(_, path, _)| path)
        .collect()
}

fn full_sorted_path_witness_paths(
    repository: &RepositoryCandidateUniverse,
    intent: &HybridRankingIntent,
    query_context: &HybridPathWitnessQueryContext,
    limit: usize,
) -> Vec<String> {
    let mut candidates = repository
        .candidates
        .iter()
        .filter_map(|candidate| {
            let score =
                hybrid_path_witness_recall_score(&candidate.relative_path, intent, query_context)?;
            Some(PathWitnessCandidate {
                score,
                repository_id: repository.repository_id.clone(),
                rel_path: candidate.relative_path.clone(),
                path: candidate.absolute_path.clone(),
                witness_provenance_ids: Vec::new(),
            })
        })
        .collect::<Vec<_>>();
    candidates.sort_by(path_witness_candidate_order);
    candidates
        .into_iter()
        .take(limit)
        .map(|candidate| candidate.rel_path)
        .collect()
}

#[test]
fn overlay_aware_path_witness_seed_universe_clones_source_candidate_universe_before_expansion()
-> FriggResult<()> {
    let root = temp_workspace_root("overlay-seed-universe-clones-source");
    let mut files = vec![
        (
            "src/auth_controller.rs".to_owned(),
            "pub fn auth_controller() {}\n".to_owned(),
        ),
        (
            "tests/unit/auth_controller_test.rs".to_owned(),
            "#[test]\nfn auth_controller_test() {}\n".to_owned(),
        ),
        (
            ".github/workflows/ci.yml".to_owned(),
            "name: ci\non: push\njobs:\n  build:\n    runs-on: ubuntu-latest\n".to_owned(),
        ),
        (
            "docs/build_notes.md".to_owned(),
            "# build notes\n".to_owned(),
        ),
    ];
    for index in 0..10 {
        let path = format!("docs/build_notes_{index:02}.md");
        files.push((path, format!("# build notes {index:02}\n")));
    }
    let borrowed_files = files
        .iter()
        .map(|(path, content)| (path.as_str(), content.as_str()))
        .collect::<Vec<_>>();
    let borrowed_paths = files
        .iter()
        .map(|(path, _)| path.as_str())
        .collect::<Vec<_>>();
    prepare_workspace(&root, &borrowed_files)?;
    seed_manifest_snapshot(&root, "repo-001", "snapshot-001", &borrowed_paths)?;

    let searcher = TextSearcher::new(FriggConfig::from_workspace_roots(vec![root.clone()])?);
    let filters = normalize_search_filters(SearchFilters::default())?;
    let universe = searcher
        .build_candidate_universe_with_attribution(
            &SearchTextQuery {
                query: String::new(),
                path_regex: None,
                limit: 8,
            },
            &filters,
        )
        .universe;
    let original_paths = universe.repositories[0]
        .candidates
        .iter()
        .map(|candidate| candidate.relative_path.clone())
        .collect::<Vec<_>>();
    let baseline_universe = universe.clone();

    let intent = HybridRankingIntent::from_query("build pipeline automation");
    let query_context = HybridPathWitnessQueryContext::from_query_text("build pipeline automation");
    let overlay_seed_universe = searcher
        .build_overlay_aware_path_witness_seed_universe(
            &searcher.path_witness_inputs(&universe, &filters, &intent, &query_context),
            &intent,
            8,
        )
        .expect("overlay-aware seed universe should build");
    let overlay_paths = overlay_seed_universe.repositories[0]
        .candidates
        .iter()
        .map(|candidate| candidate.relative_path.clone())
        .collect::<Vec<_>>();

    assert_eq!(
        universe, baseline_universe,
        "overlay-aware frontier preparation should not mutate the source candidate universe"
    );
    assert_eq!(
        universe.repositories[0]
            .candidates
            .iter()
            .map(|candidate| candidate.relative_path.clone())
            .collect::<Vec<_>>(),
        original_paths,
        "overlay-aware frontier preparation should preserve the source candidate order"
    );
    assert!(
        overlay_paths
            .iter()
            .any(|path| path == ".github/workflows/ci.yml"),
        "overlay-aware seed selection should recover hidden CI workflows: {overlay_paths:?}"
    );
    assert_ne!(
        overlay_paths, original_paths,
        "overlay-aware seed selection should produce a cloned frontier with overlay-only additions"
    );

    cleanup_workspace(&root);
    Ok(())
}

#[test]
fn base_path_witness_seed_paths_tie_break_equal_scores_by_relative_path() -> FriggResult<()> {
    let root = temp_workspace_root("overlay-seed-frontier-sort");
    prepare_workspace(
        &root,
        &[
            ("docs/build_notes_00.md", "# build notes 00\n"),
            ("docs/build_notes_01.md", "# build notes 01\n"),
        ],
    )?;
    seed_manifest_snapshot(
        &root,
        "repo-001",
        "snapshot-001",
        &["docs/build_notes_00.md", "docs/build_notes_01.md"],
    )?;

    let searcher = TextSearcher::new(FriggConfig::from_workspace_roots(vec![root.clone()])?);
    let universe = searcher
        .build_candidate_universe_with_attribution(
            &SearchTextQuery {
                query: String::new(),
                path_regex: None,
                limit: 8,
            },
            &normalize_search_filters(SearchFilters::default())?,
        )
        .universe;
    let repository = universe
        .repositories
        .first()
        .expect("expected manifest-backed repository");
    let intent = HybridRankingIntent::from_query("build pipeline automation");
    let query_context = HybridPathWitnessQueryContext::from_query_text("build pipeline automation");

    let seed_paths = base_path_witness_seed_paths(repository, &intent, &query_context, 8);

    assert_eq!(
        seed_paths[0], "docs/build_notes_00.md",
        "equal-scoring frontier candidates should sort deterministically by relative path"
    );
    assert_eq!(
        seed_paths[1], "docs/build_notes_01.md",
        "equal-scoring frontier candidates should preserve a stable relative-path tie-break"
    );

    cleanup_workspace(&root);
    Ok(())
}

#[test]
fn path_witness_recall_frontier_matches_full_sort_under_crowding() -> FriggResult<()> {
    let root = temp_workspace_root("path-witness-frontier-crowding");
    let mut files = Vec::new();
    let mut manifest_paths = Vec::new();
    for index in 0..20 {
        let path = format!("docs/build_notes_{index:02}.md");
        files.push((
            path.clone(),
            format!("# build pipeline {index:02}\nautomation notes\n"),
        ));
        manifest_paths.push(path);
    }
    let borrowed_files = files
        .iter()
        .map(|(path, content)| (path.as_str(), content.as_str()))
        .collect::<Vec<_>>();
    let borrowed_paths = manifest_paths
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>();
    prepare_workspace(&root, &borrowed_files)?;
    seed_manifest_snapshot(&root, "repo-001", "snapshot-001", &borrowed_paths)?;

    let searcher = TextSearcher::new(FriggConfig::from_workspace_roots(vec![root.clone()])?);
    let filters = normalize_search_filters(SearchFilters::default())?;
    let universe = searcher
        .build_candidate_universe_with_attribution(
            &SearchTextQuery {
                query: String::new(),
                path_regex: None,
                limit: 5,
            },
            &filters,
        )
        .universe;
    let repository = universe
        .repositories
        .first()
        .expect("expected manifest-backed repository");
    let intent = HybridRankingIntent::from_query("build pipeline automation");
    let query_context = HybridPathWitnessQueryContext::from_query_text("build pipeline automation");
    let frontier = policy::plan_path_witness_frontier(&intent, 5);

    let expected_paths = full_sorted_path_witness_paths(
        repository,
        &intent,
        &query_context,
        frontier.materialized_limit,
    );
    let output = searcher.search_path_witness_recall_in_universe(
        "build pipeline automation",
        &universe,
        searcher.path_witness_inputs(&universe, &filters, &intent, &query_context),
        5,
        &intent,
    )?;
    let actual_paths = output
        .matches
        .into_iter()
        .map(|entry| entry.path)
        .collect::<Vec<_>>();

    assert_eq!(
        actual_paths, expected_paths,
        "bounded witness frontier should preserve the same deterministic top-k as the full-sort baseline"
    );

    cleanup_workspace(&root);
    Ok(())
}

#[test]
fn hybrid_test_subject_projection_materializes_manifest_projection_rows() -> FriggResult<()> {
    let root = temp_workspace_root("test-subject-projection-materialization");
    prepare_workspace(
        &root,
        &[
            ("src/user_service.rs", "pub fn user_service() {}\n"),
            (
                "tests/unit/user_service_test.rs",
                "#[test]\nfn user_service_test() {}\n",
            ),
            ("src/auth.py", "def auth():\n    return True\n"),
            (
                "tests/integration/auth_spec.py",
                "def test_auth():\n    assert auth()\n",
            ),
        ],
    )?;
    seed_manifest_snapshot(
        &root,
        "repo-001",
        "snapshot-001",
        &[
            "src/user_service.rs",
            "tests/unit/user_service_test.rs",
            "src/auth.py",
            "tests/integration/auth_spec.py",
        ],
    )?;

    let db_path = resolve_provenance_db_path(&root)?;
    let storage = Storage::new(db_path);
    assert!(
        storage
            .load_test_subject_projections_for_repository_snapshot("repo-001", "snapshot-001")?
            .is_empty(),
        "test subject projection rows should start empty before the first overlay load"
    );

    let searcher = TextSearcher::new(FriggConfig::from_workspace_roots(vec![root.clone()])?);
    let universe = searcher
        .build_candidate_universe_with_attribution(
            &SearchTextQuery {
                query: String::new(),
                path_regex: None,
                limit: 32,
            },
            &normalize_search_filters(SearchFilters::default())?,
        )
        .universe;
    let repository = universe
        .repositories
        .first()
        .expect("expected manifest-backed repository");

    let projections = searcher
        .load_or_build_test_subject_projections_for_repository(repository, "snapshot-001")
        .expect("test subject projections should build");
    assert_eq!(projections.len(), 2);
    let cached_projections = searcher
        .load_or_build_test_subject_projections_for_repository(repository, "snapshot-001")
        .expect("test subject projections should come from cache");
    assert!(std::sync::Arc::ptr_eq(&projections, &cached_projections));

    let rows = storage
        .load_test_subject_projections_for_repository_snapshot("repo-001", "snapshot-001")?;
    assert_eq!(rows.len(), 2);

    cleanup_workspace(&root);
    Ok(())
}

#[test]
fn hybrid_test_subject_projection_rebuilds_partial_snapshot_rows() -> FriggResult<()> {
    let root = temp_workspace_root("test-subject-projection-partial-rebuild");
    prepare_workspace(
        &root,
        &[
            ("src/user_service.rs", "pub fn user_service() {}\n"),
            (
                "tests/unit/user_service_test.rs",
                "#[test]\nfn user_service_test() {}\n",
            ),
            ("src/auth.py", "def auth():\n    return True\n"),
            (
                "tests/integration/auth_spec.py",
                "def test_auth():\n    assert auth()\n",
            ),
        ],
    )?;
    seed_manifest_snapshot(
        &root,
        "repo-001",
        "snapshot-001",
        &[
            "src/user_service.rs",
            "tests/unit/user_service_test.rs",
            "src/auth.py",
            "tests/integration/auth_spec.py",
        ],
    )?;

    let db_path = resolve_provenance_db_path(&root)?;
    let storage = Storage::new(db_path);
    storage.replace_test_subject_projections_for_repository_snapshot(
        "repo-001",
        "snapshot-001",
        &[crate::storage::TestSubjectProjection {
            test_path: "tests/unit/user_service_test.rs".to_owned(),
            subject_path: "src/user_service.rs".to_owned(),
            shared_terms: vec!["user".to_owned(), "service".to_owned()],
            score_hint: 19,
            flags_json: r#"{"exact_stem_match":true}"#.to_owned(),
        }],
    )?;

    let searcher = TextSearcher::new(FriggConfig::from_workspace_roots(vec![root.clone()])?);
    let universe = searcher
        .build_candidate_universe_with_attribution(
            &SearchTextQuery {
                query: String::new(),
                path_regex: None,
                limit: 32,
            },
            &normalize_search_filters(SearchFilters::default())?,
        )
        .universe;
    let repository = universe
        .repositories
        .first()
        .expect("expected manifest-backed repository");

    let projections = searcher
        .load_or_build_test_subject_projections_for_repository(repository, "snapshot-001")
        .expect("partial test subject rows should rebuild");
    assert_eq!(projections.len(), 2);
    let cached_projections = searcher
        .load_or_build_test_subject_projections_for_repository(repository, "snapshot-001")
        .expect("rebuilt test subject projections should reuse the snapshot cache");
    assert!(std::sync::Arc::ptr_eq(&projections, &cached_projections));

    let rows = storage
        .load_test_subject_projections_for_repository_snapshot("repo-001", "snapshot-001")?;
    assert_eq!(rows.len(), 2);

    cleanup_workspace(&root);
    Ok(())
}

#[test]
fn projected_path_witness_candidates_treat_partial_test_subject_rows_as_read_only_fallback()
-> FriggResult<()> {
    let root = temp_workspace_root("test-subject-projection-readonly-fallback");
    prepare_workspace(
        &root,
        &[
            ("src/user_service.rs", "pub fn user_service() {}\n"),
            (
                "tests/unit/user_service_test.rs",
                "#[test]\nfn user_service_test() {}\n",
            ),
            ("src/auth.py", "def auth():\n    return True\n"),
            (
                "tests/integration/auth_spec.py",
                "def test_auth():\n    assert auth()\n",
            ),
        ],
    )?;
    seed_manifest_snapshot(
        &root,
        "repo-001",
        "snapshot-001",
        &[
            "src/user_service.rs",
            "tests/unit/user_service_test.rs",
            "src/auth.py",
            "tests/integration/auth_spec.py",
        ],
    )?;

    let db_path = resolve_provenance_db_path(&root)?;
    let storage = Storage::new(db_path);
    storage.replace_retrieval_projection_bundle_for_repository_snapshot(
        "repo-001",
        "snapshot-001",
        crate::storage::RetrievalProjectionBundle {
            scip_key: String::new(),
            heads: vec![crate::storage::RetrievalProjectionHeadRecord {
                family: "test_subject".to_owned(),
                heuristic_version: TEST_SUBJECT_PROJECTION_HEURISTIC_VERSION,
                input_modes: vec!["path".to_owned()],
                row_count: 2,
            }],
            path_witness: Vec::new(),
            test_subject: vec![crate::storage::TestSubjectProjection {
                test_path: "tests/unit/user_service_test.rs".to_owned(),
                subject_path: "src/user_service.rs".to_owned(),
                shared_terms: vec!["user".to_owned(), "service".to_owned()],
                score_hint: 19,
                flags_json: r#"{"exact_stem_match":true}"#.to_owned(),
            }],
            entrypoint_surface: Vec::new(),
            path_relations: Vec::new(),
            subtree_coverage: Vec::new(),
            path_surface_terms: Vec::new(),
            path_anchor_sketches: Vec::new(),
        },
    )?;

    let searcher = TextSearcher::new(FriggConfig::from_workspace_roots(vec![root.clone()])?);
    let universe = searcher
        .build_candidate_universe_with_attribution(
            &SearchTextQuery {
                query: String::new(),
                path_regex: None,
                limit: 32,
            },
            &normalize_search_filters(SearchFilters::default())?,
        )
        .universe;
    let repository = universe
        .repositories
        .first()
        .expect("expected manifest-backed repository");
    let intent = HybridRankingIntent::from_query("user service tests");
    let query_context = HybridPathWitnessQueryContext::from_query_text("user service tests");
    let scores = searcher.projection_store_service.path_witness_scores(
        repository,
        repository,
        &intent,
        &query_context,
    );
    let candidates = searcher
        .projected_path_witness_candidates_for_repository(
            repository,
            repository,
            &scores.base,
            scores.overlay_boosts,
            &query_context,
        )
        .expect("projected path witness candidates should load");

    let test_candidate = candidates
        .iter()
        .find(|candidate| candidate.rel_path == "tests/unit/user_service_test.rs")
        .expect("test companion should be present");
    assert!(
        test_candidate
            .witness_provenance_ids
            .iter()
            .any(|id| id.starts_with("overlay:test_subject:test:")),
        "test companion should still receive test-subject overlay provenance from live fallback"
    );

    let rows = storage
        .load_test_subject_projections_for_repository_snapshot("repo-001", "snapshot-001")?;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].test_path, "tests/unit/user_service_test.rs");
    assert_eq!(rows[0].subject_path, "src/user_service.rs");

    cleanup_workspace(&root);
    Ok(())
}

#[test]
fn hybrid_entrypoint_surface_projection_materializes_and_reuses_snapshot_cache() -> FriggResult<()>
{
    let root = temp_workspace_root("entrypoint-surface-projection-cache");
    prepare_workspace(
        &root,
        &[
            (
                "Cargo.toml",
                "[package]\nname = \"fixture\"\nversion = \"0.1.0\"\n",
            ),
            ("src/main.rs", "fn main() {}\n"),
            (".github/workflows/ci.yml", "name: ci\n"),
        ],
    )?;
    seed_manifest_snapshot(
        &root,
        "repo-001",
        "snapshot-001",
        &["Cargo.toml", "src/main.rs", ".github/workflows/ci.yml"],
    )?;

    let searcher = TextSearcher::new(FriggConfig::from_workspace_roots(vec![root.clone()])?);
    assert_eq!(searcher.entrypoint_surface_projection_cache_len(), 0);

    let universe = searcher
        .build_candidate_universe_with_attribution(
            &SearchTextQuery {
                query: String::new(),
                path_regex: None,
                limit: 32,
            },
            &normalize_search_filters(SearchFilters::default())?,
        )
        .universe;
    let repository = universe
        .repositories
        .first()
        .expect("expected manifest-backed repository");

    let first = searcher
        .load_or_build_entrypoint_surface_projections_for_repository(repository, "snapshot-001")
        .expect("entrypoint surfaces should build");
    assert!(
        first
            .iter()
            .any(|projection| projection.path == "Cargo.toml"),
        "entrypoint surface projection should retain runtime config artifacts"
    );
    assert!(
        first
            .iter()
            .any(|projection| projection.path == "src/main.rs"),
        "entrypoint surface projection should retain runtime entrypoints"
    );
    assert!(
        first
            .iter()
            .any(|projection| projection.path == ".github/workflows/ci.yml"),
        "entrypoint surface projection should retain workflow surfaces"
    );
    assert_eq!(searcher.entrypoint_surface_projection_cache_len(), 1);

    let second = searcher
        .load_or_build_entrypoint_surface_projections_for_repository(repository, "snapshot-001")
        .expect("cached entrypoint surfaces should load");
    assert_eq!(&*first, &*second);

    cleanup_workspace(&root);
    Ok(())
}

#[test]
fn projected_path_witness_candidates_apply_test_subject_overlay_boosts() -> FriggResult<()> {
    let root = temp_workspace_root("test-subject-overlay-candidate-boosts");
    prepare_workspace(
        &root,
        &[
            ("src/user_service.rs", "pub fn user_service() {}\n"),
            ("src/other.rs", "pub fn other() {}\n"),
            (
                "tests/unit/user_service_test.rs",
                "#[test]\nfn user_service_test() {}\n",
            ),
        ],
    )?;
    seed_manifest_snapshot(
        &root,
        "repo-001",
        "snapshot-001",
        &[
            "src/user_service.rs",
            "src/other.rs",
            "tests/unit/user_service_test.rs",
        ],
    )?;

    let searcher = TextSearcher::new(FriggConfig::from_workspace_roots(vec![root.clone()])?);
    let universe = searcher
        .build_candidate_universe_with_attribution(
            &SearchTextQuery {
                query: String::new(),
                path_regex: None,
                limit: 32,
            },
            &normalize_search_filters(SearchFilters::default())?,
        )
        .universe;
    let repository = universe
        .repositories
        .first()
        .expect("expected manifest-backed repository");
    let intent = HybridRankingIntent::from_query("user service tests");
    let query_context = HybridPathWitnessQueryContext::from_query_text("user service tests");
    let scores = searcher.projection_store_service.path_witness_scores(
        repository,
        repository,
        &intent,
        &query_context,
    );
    let candidates = searcher
        .projected_path_witness_candidates_for_repository(
            repository,
            repository,
            &scores.base,
            scores.overlay_boosts,
            &query_context,
        )
        .expect("projected path witness candidates should load");

    let test_candidate = candidates
        .iter()
        .find(|candidate| candidate.rel_path == "tests/unit/user_service_test.rs")
        .expect("test companion should be present");
    let baseline_test_score = hybrid_path_witness_recall_score_for_projection(
        "tests/unit/user_service_test.rs",
        &StoredPathWitnessProjection::from_path("tests/unit/user_service_test.rs"),
        &intent,
        &query_context,
    )
    .expect("baseline test witness score should exist");
    assert!(
        test_candidate.score > baseline_test_score,
        "test companion should receive an overlay boost beyond baseline recall"
    );
    assert!(
        test_candidate
            .witness_provenance_ids
            .iter()
            .any(|id| id.starts_with("overlay:test_subject:test:")),
        "test companion should carry test-subject overlay provenance"
    );

    let subject_candidate = candidates
        .iter()
        .find(|candidate| candidate.rel_path == "src/user_service.rs")
        .expect("runtime subject should be present");
    assert!(
        subject_candidate
            .witness_provenance_ids
            .iter()
            .any(|id| id.starts_with("overlay:test_subject:subject:")),
        "runtime subject should carry reverse test-subject overlay provenance"
    );

    cleanup_workspace(&root);
    Ok(())
}

#[test]
fn projected_path_witness_candidates_apply_entrypoint_surface_overlay_boosts() -> FriggResult<()> {
    let root = temp_workspace_root("entrypoint-surface-overlay-candidate-boosts");
    prepare_workspace(
        &root,
        &[
            (
                "Cargo.toml",
                "[package]\nname = \"fixture\"\nversion = \"0.1.0\"\n",
            ),
            ("src/main.rs", "fn main() {}\n"),
            ("README.md", "# docs\n"),
        ],
    )?;
    seed_manifest_snapshot(
        &root,
        "repo-001",
        "snapshot-001",
        &["Cargo.toml", "src/main.rs", "README.md"],
    )?;

    let searcher = TextSearcher::new(FriggConfig::from_workspace_roots(vec![root.clone()])?);
    let universe = searcher
        .build_candidate_universe_with_attribution(
            &SearchTextQuery {
                query: String::new(),
                path_regex: None,
                limit: 32,
            },
            &normalize_search_filters(SearchFilters::default())?,
        )
        .universe;
    let repository = universe
        .repositories
        .first()
        .expect("expected manifest-backed repository");
    let intent = HybridRankingIntent::from_query("runtime config manifest settings");
    let query_context =
        HybridPathWitnessQueryContext::from_query_text("runtime config manifest settings");
    let scores = searcher.projection_store_service.path_witness_scores(
        repository,
        repository,
        &intent,
        &query_context,
    );
    let candidates = searcher
        .projected_path_witness_candidates_for_repository(
            repository,
            repository,
            &scores.base,
            scores.overlay_boosts,
            &query_context,
        )
        .expect("projected path witness candidates should load");

    let cargo_candidate = candidates
        .iter()
        .find(|candidate| candidate.rel_path == "Cargo.toml")
        .expect("runtime config artifact should be present");
    let baseline_cargo_score = hybrid_path_witness_recall_score_for_projection(
        "Cargo.toml",
        &StoredPathWitnessProjection::from_path("Cargo.toml"),
        &intent,
        &query_context,
    )
    .expect("baseline Cargo.toml witness score should exist");
    assert!(
        cargo_candidate.score > baseline_cargo_score,
        "runtime config artifact should receive an entrypoint-surface overlay boost"
    );
    assert!(
        cargo_candidate
            .witness_provenance_ids
            .iter()
            .any(|id| id.starts_with("overlay:entrypoint_surface:config:")),
        "runtime config artifact should carry entrypoint-surface overlay provenance"
    );

    cleanup_workspace(&root);
    Ok(())
}

#[test]
fn projected_path_witness_candidates_apply_relation_overlay_boosts_from_snapshot_rows()
-> FriggResult<()> {
    let root = temp_workspace_root("relation-overlay-candidate-boosts");
    prepare_workspace(
        &root,
        &[
            (
                "packages/editor-ui/src/main.ts",
                "export const start = true;\n",
            ),
            (
                "packages/editor-ui/package.json",
                "{ \"name\": \"editor-ui\", \"version\": \"0.1.0\" }\n",
            ),
            ("README.md", "# docs\n"),
        ],
    )?;
    seed_manifest_snapshot(
        &root,
        "repo-001",
        "snapshot-001",
        &[
            "packages/editor-ui/src/main.ts",
            "packages/editor-ui/package.json",
            "README.md",
        ],
    )?;

    let db_path = resolve_provenance_db_path(&root)?;
    let storage = Storage::new(db_path);
    let path_witness = build_path_witness_projection_records_from_paths(&[
        "packages/editor-ui/src/main.ts".to_owned(),
        "packages/editor-ui/package.json".to_owned(),
        "README.md".to_owned(),
    ])?;
    storage.replace_retrieval_projection_bundle_for_repository_snapshot(
        "repo-001",
        "snapshot-001",
        crate::storage::RetrievalProjectionBundle {
            scip_key: String::new(),
            heads: vec![
                crate::storage::RetrievalProjectionHeadRecord {
                    family: "path_witness".to_owned(),
                    heuristic_version: 1,
                    input_modes: vec!["path".to_owned()],
                    row_count: path_witness.len(),
                },
                crate::storage::RetrievalProjectionHeadRecord {
                    family: "path_relation".to_owned(),
                    heuristic_version: 2,
                    input_modes: vec!["path".to_owned()],
                    row_count: 1,
                },
                crate::storage::RetrievalProjectionHeadRecord {
                    family: "path_surface_term".to_owned(),
                    heuristic_version: 2,
                    input_modes: vec!["path".to_owned()],
                    row_count: 2,
                },
            ],
            path_witness,
            test_subject: Vec::new(),
            entrypoint_surface: Vec::new(),
            path_relations: vec![crate::storage::PathRelationProjection {
                src_path: "packages/editor-ui/src/main.ts".to_owned(),
                dst_path: "packages/editor-ui/package.json".to_owned(),
                relation_kind: "entrypoint_package".to_owned(),
                evidence_source: "path".to_owned(),
                src_symbol_id: None,
                dst_symbol_id: None,
                src_family_bits: family_bits_for_projection(
                    &StoredPathWitnessProjection::from_path("packages/editor-ui/src/main.ts"),
                ),
                dst_family_bits: family_bits_for_projection(
                    &StoredPathWitnessProjection::from_path("packages/editor-ui/package.json"),
                ),
                shared_terms: vec!["runtime".to_owned(), "manifest".to_owned()],
                score_hint: 24,
            }],
            subtree_coverage: Vec::new(),
            path_surface_terms: vec![
                crate::storage::PathSurfaceTermProjection {
                    path: "packages/editor-ui/src/main.ts".to_owned(),
                    term_weights: [
                        ("runtime".to_owned(), 3u16),
                        ("config".to_owned(), 3u16),
                        ("manifest".to_owned(), 4u16),
                    ]
                    .into_iter()
                    .collect(),
                    exact_terms: vec![
                        "runtime".to_owned(),
                        "config".to_owned(),
                        "manifest".to_owned(),
                    ],
                },
                crate::storage::PathSurfaceTermProjection {
                    path: "packages/editor-ui/package.json".to_owned(),
                    term_weights: [("package".to_owned(), 3u16), ("manifest".to_owned(), 2u16)]
                        .into_iter()
                        .collect(),
                    exact_terms: vec!["package".to_owned(), "manifest".to_owned()],
                },
            ],
            path_anchor_sketches: Vec::new(),
        },
    )?;

    let searcher = TextSearcher::new(FriggConfig::from_workspace_roots(vec![root.clone()])?);
    let universe = searcher
        .build_candidate_universe_with_attribution(
            &SearchTextQuery {
                query: String::new(),
                path_regex: None,
                limit: 32,
            },
            &normalize_search_filters(SearchFilters::default())?,
        )
        .universe;
    let repository = universe
        .repositories
        .first()
        .expect("expected manifest-backed repository");
    let intent = HybridRankingIntent::from_query("runtime config manifest settings");
    let query_context =
        HybridPathWitnessQueryContext::from_query_text("runtime config manifest settings");
    let scores = searcher.projection_store_service.path_witness_scores(
        repository,
        repository,
        &intent,
        &query_context,
    );
    let candidates = searcher
        .projected_path_witness_candidates_for_repository(
            repository,
            repository,
            &scores.base,
            scores.overlay_boosts,
            &query_context,
        )
        .expect("projected path witness candidates should load");

    let package_candidate = candidates
        .iter()
        .find(|candidate| candidate.rel_path == "packages/editor-ui/package.json")
        .expect("package surface should be present");
    assert!(
        package_candidate.score > 0.0,
        "relation-backed companion surface should remain recallable"
    );
    assert!(
        package_candidate
            .witness_provenance_ids
            .iter()
            .any(|id| id.starts_with("overlay:path_relation:entrypoint_package:dst:")),
        "package surface should carry relation-overlay provenance"
    );

    cleanup_workspace(&root);
    Ok(())
}

#[test]
fn overlay_aware_path_witness_seed_universe_promotes_reverse_subject_companions() -> FriggResult<()>
{
    let root = temp_workspace_root("overlay-seed-reverse-subject-recall");
    let mut files = vec![
        (
            "src/auth_controller.rs".to_owned(),
            "pub fn auth_controller() {}\n".to_owned(),
        ),
        (
            "tests/unit/auth_controller_test.rs".to_owned(),
            "#[test]\nfn auth_controller_test() {}\n".to_owned(),
        ),
    ];
    let mut manifest_paths = vec![
        "src/auth_controller.rs".to_owned(),
        "tests/unit/auth_controller_test.rs".to_owned(),
    ];
    for index in 0..12 {
        let path = format!("tests/unit/auth_controller_variant_{index:02}_test.rs");
        files.push((
            path.clone(),
            format!("#[test]\nfn auth_controller_variant_{index:02}_test() {{}}\n"),
        ));
        manifest_paths.push(path);
    }
    let borrowed_files = files
        .iter()
        .map(|(path, content)| (path.as_str(), content.as_str()))
        .collect::<Vec<_>>();
    let borrowed_paths = manifest_paths
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>();
    prepare_workspace(&root, &borrowed_files)?;
    seed_manifest_snapshot(&root, "repo-001", "snapshot-001", &borrowed_paths)?;

    let searcher = TextSearcher::new(FriggConfig::from_workspace_roots(vec![root.clone()])?);
    let filters = normalize_search_filters(SearchFilters::default())?;
    let universe = searcher
        .build_candidate_universe_with_attribution(
            &SearchTextQuery {
                query: String::new(),
                path_regex: None,
                limit: 8,
            },
            &filters,
        )
        .universe;
    let repository = universe
        .repositories
        .first()
        .expect("expected manifest-backed repository");
    let intent = HybridRankingIntent::from_query("auth controller test coverage");
    let query_context =
        HybridPathWitnessQueryContext::from_query_text("auth controller test coverage");

    let baseline_paths = base_path_witness_seed_paths(repository, &intent, &query_context, 8);
    assert!(
        !baseline_paths
            .iter()
            .any(|path| path == "src/auth_controller.rs"),
        "baseline seed selection should crowd out the related runtime subject: {baseline_paths:?}"
    );

    let overlay_seed_universe = searcher
        .build_overlay_aware_path_witness_seed_universe(
            &searcher.path_witness_inputs(&universe, &filters, &intent, &query_context),
            &intent,
            8,
        )
        .expect("overlay-aware seed universe should build");
    let overlay_paths = overlay_seed_universe.repositories[0]
        .candidates
        .iter()
        .map(|candidate| candidate.relative_path.clone())
        .collect::<Vec<_>>();
    assert!(
        overlay_paths
            .iter()
            .any(|path| path == "src/auth_controller.rs"),
        "overlay-aware seed selection should recover the related runtime subject: {overlay_paths:?}"
    );

    cleanup_workspace(&root);
    Ok(())
}

#[test]
fn hybrid_search_recalls_reverse_subject_runtime_files_for_test_focus_queries() -> FriggResult<()> {
    let root = temp_workspace_root("overlay-hybrid-reverse-subject-recall");
    let mut files = vec![
        (
            "src/auth_controller.rs".to_owned(),
            "pub fn auth_controller() {}\n".to_owned(),
        ),
        (
            "tests/unit/auth_controller_test.rs".to_owned(),
            "#[test]\nfn auth_controller_test() {}\n".to_owned(),
        ),
    ];
    let mut manifest_paths = vec![
        "src/auth_controller.rs".to_owned(),
        "tests/unit/auth_controller_test.rs".to_owned(),
    ];
    for index in 0..12 {
        let path = format!("tests/unit/auth_controller_variant_{index:02}_test.rs");
        files.push((
            path.clone(),
            format!("#[test]\nfn auth_controller_variant_{index:02}_test() {{}}\n"),
        ));
        manifest_paths.push(path);
    }
    let borrowed_files = files
        .iter()
        .map(|(path, content)| (path.as_str(), content.as_str()))
        .collect::<Vec<_>>();
    let borrowed_paths = manifest_paths
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>();
    prepare_workspace(&root, &borrowed_files)?;
    seed_manifest_snapshot(&root, "repo-001", "snapshot-001", &borrowed_paths)?;

    let searcher = TextSearcher::new(FriggConfig::from_workspace_roots(vec![root.clone()])?);
    let output = searcher.search_hybrid(SearchHybridQuery {
        query: "auth controller test coverage".to_owned(),
        limit: 5,
        weights: HybridChannelWeights::default(),
        semantic: Some(false),
    })?;
    let witness_paths = output
        .channel_results
        .iter()
        .find(|result| result.channel == crate::domain::EvidenceChannel::PathSurfaceWitness)
        .map(|result| {
            result
                .hits
                .iter()
                .map(|hit| hit.document.path.clone())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    assert!(
        witness_paths
            .iter()
            .any(|path| path == "src/auth_controller.rs"),
        "path witness recall should materialize the reverse runtime subject companion: {witness_paths:?}"
    );

    assert!(
        output
            .matches
            .iter()
            .any(|entry| entry.document.path == "src/auth_controller.rs"),
        "overlay-aware hybrid search should retain reverse runtime subject companions for test-focus queries: {:?}",
        output
            .matches
            .iter()
            .map(|entry| entry.document.path.clone())
            .collect::<Vec<_>>()
    );

    cleanup_workspace(&root);
    Ok(())
}

#[test]
fn hybrid_search_finds_the_same_text_with_and_without_scip_files() -> FriggResult<()> {
    let root = temp_workspace_root("text-with-scip-files");
    // The paths of `assets.rs` and `colors.rs` have no word of the question, their text does. SCIP
    // relates `assets.rs` to the entrypoint, and names a variable in the test of `colors.rs` `binary`.
    let files = [
        ("build/flow.rs", "// build flow\nfn flow() {}\n"),
        ("src/main.rs", "use crate::assets::Assets;\nfn main() {}\n"),
        ("src/assets.rs", "pub struct Assets; // binary\n"),
        ("crates/theme/src/colors.rs", "pub struct Red; // binary\n"),
        (
            "crates/theme/tests/colors.rs",
            "fn check() { let binary = 0; }\n",
        ),
    ];
    let paths = files.map(|(path, _)| path);
    prepare_workspace(&root, &files)?;
    seed_manifest_snapshot(&root, "repo-001", "snapshot-001", &paths)?;
    let texts_found = || -> FriggResult<Vec<String>> {
        let bundle = crate::searcher::retrieval_projection::build_retrieval_projection_bundle(
            "repo-001",
            &root,
            &paths.map(str::to_owned),
            &Default::default(),
        )?
        .0;
        Storage::new(resolve_provenance_db_path(&root)?)
            .replace_retrieval_projection_bundle_for_repository_snapshot(
                "repo-001",
                "snapshot-001",
                bundle,
            )?;
        let searcher = TextSearcher::new(FriggConfig::from_workspace_roots(vec![root.clone()])?);
        let output = searcher.search_hybrid(SearchHybridQuery {
            query: "Which files define the binary entrypoint and build flow?".to_owned(),
            limit: 5,
            weights: HybridChannelWeights::default(),
            semantic: Some(false),
        })?;
        let mut texts = output
            .channel_results
            .into_iter()
            .filter(|result| result.channel == crate::domain::EvidenceChannel::LexicalManifest)
            .flat_map(|result| result.hits)
            .flat_map(|hit| hit.provenance_ids)
            .collect::<Vec<_>>();
        texts.sort();
        Ok(texts)
    };

    let without_scip = texts_found()?;
    for word in [
        "text:src/assets.rs:1:23",
        "text:crates/theme/src/colors.rs:1:20",
    ] {
        assert!(without_scip.contains(&word.to_owned()), "{without_scip:?}");
    }

    let scip = root.join(".frigg/scip");
    fs::create_dir_all(&scip).map_err(FriggError::Io)?;
    fs::write(
        scip.join("fixture.json"),
        r#"{"documents": [
            {"relative_path": "src/assets.rs",
             "occurrences": [{"symbol": "pkg assets/Assets#", "range": [0, 11, 17], "symbol_roles": 1}],
             "symbols": [{"symbol": "pkg assets/Assets#", "display_name": "Assets", "kind": "struct"}]},
            {"relative_path": "crates/theme/tests/colors.rs",
             "occurrences": [{"symbol": "local 0", "range": [0, 17, 23], "symbol_roles": 1}],
             "symbols": [{"symbol": "local 0", "display_name": "binary", "kind": "variable"}]},
            {"relative_path": "src/main.rs",
             "occurrences": [{"symbol": "pkg assets/Assets#", "range": [0, 19, 25]}]}
        ]}"#,
    )
    .map_err(FriggError::Io)?;
    assert_eq!(texts_found()?, without_scip);

    cleanup_workspace(&root);
    Ok(())
}

#[test]
fn overlay_aware_path_witness_seed_universe_recalls_hidden_ci_workflows() -> FriggResult<()> {
    let root = temp_workspace_root("overlay-seed-ci-workflow-recall");
    let mut files = vec![
        ("src/main.rs".to_owned(), "fn main() {}\n".to_owned()),
        (
            ".github/workflows/ci.yml".to_owned(),
            "name: ci\non: push\njobs:\n  build:\n    runs-on: ubuntu-latest\n".to_owned(),
        ),
    ];
    let mut manifest_paths = vec![
        "src/main.rs".to_owned(),
        ".github/workflows/ci.yml".to_owned(),
    ];
    for index in 0..12 {
        let path = format!("docs/build_pipeline_{index:02}.md");
        files.push((
            path.clone(),
            format!("# build pipeline {index:02}\nautomation notes\n"),
        ));
        manifest_paths.push(path);
    }
    let borrowed_files = files
        .iter()
        .map(|(path, content)| (path.as_str(), content.as_str()))
        .collect::<Vec<_>>();
    let borrowed_paths = manifest_paths
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>();
    prepare_workspace(&root, &borrowed_files)?;
    seed_manifest_snapshot(&root, "repo-001", "snapshot-001", &borrowed_paths)?;

    let searcher = TextSearcher::new(FriggConfig::from_workspace_roots(vec![root.clone()])?);
    let filters = normalize_search_filters(SearchFilters::default())?;
    let universe = searcher
        .build_candidate_universe_with_attribution(
            &SearchTextQuery {
                query: String::new(),
                path_regex: None,
                limit: 8,
            },
            &filters,
        )
        .universe;
    let repository = universe
        .repositories
        .first()
        .expect("expected manifest-backed repository");
    let intent = HybridRankingIntent::from_query("build pipeline automation");
    let query_context = HybridPathWitnessQueryContext::from_query_text("build pipeline automation");
    let baseline_paths = base_path_witness_seed_paths(repository, &intent, &query_context, 8);
    assert!(
        !baseline_paths
            .iter()
            .any(|path| path == ".github/workflows/ci.yml"),
        "baseline seed selection should crowd out the CI workflow artifact: {baseline_paths:?}"
    );

    let overlay_seed_universe = searcher
        .build_overlay_aware_path_witness_seed_universe(
            &searcher.path_witness_inputs(&universe, &filters, &intent, &query_context),
            &intent,
            8,
        )
        .expect("overlay-aware seed universe should build");
    let overlay_paths = overlay_seed_universe.repositories[0]
        .candidates
        .iter()
        .map(|candidate| candidate.relative_path.clone())
        .collect::<Vec<_>>();
    assert!(
        overlay_paths
            .iter()
            .any(|path| path == ".github/workflows/ci.yml"),
        "overlay-aware seed selection should recover hidden CI workflows: {overlay_paths:?}"
    );

    cleanup_workspace(&root);
    Ok(())
}

#[test]
fn hybrid_search_recalls_ci_workflows_for_build_pipeline_queries() -> FriggResult<()> {
    let root = temp_workspace_root("overlay-hybrid-ci-workflow-recall");
    let mut files = vec![
        ("src/main.rs".to_owned(), "fn main() {}\n".to_owned()),
        (
            ".github/workflows/ci.yml".to_owned(),
            "name: ci\non: push\njobs:\n  build:\n    runs-on: ubuntu-latest\n".to_owned(),
        ),
    ];
    let mut manifest_paths = vec![
        "src/main.rs".to_owned(),
        ".github/workflows/ci.yml".to_owned(),
    ];
    for index in 0..12 {
        let path = format!("docs/build_pipeline_{index:02}.md");
        files.push((
            path.clone(),
            format!("# build pipeline {index:02}\nautomation notes\n"),
        ));
        manifest_paths.push(path);
    }
    let borrowed_files = files
        .iter()
        .map(|(path, content)| (path.as_str(), content.as_str()))
        .collect::<Vec<_>>();
    let borrowed_paths = manifest_paths
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>();
    prepare_workspace(&root, &borrowed_files)?;
    seed_manifest_snapshot(&root, "repo-001", "snapshot-001", &borrowed_paths)?;

    let searcher = TextSearcher::new(FriggConfig::from_workspace_roots(vec![root.clone()])?);
    let output = searcher.search_hybrid(SearchHybridQuery {
        query: "build pipeline automation".to_owned(),
        limit: 5,
        weights: HybridChannelWeights::default(),
        semantic: Some(false),
    })?;

    assert!(
        output
            .matches
            .iter()
            .any(|entry| entry.document.path == ".github/workflows/ci.yml"),
        "overlay-aware hybrid search should retain CI workflows for build pipeline queries: {:?}",
        output
            .matches
            .iter()
            .map(|entry| entry.document.path.clone())
            .collect::<Vec<_>>()
    );

    cleanup_workspace(&root);
    Ok(())
}

#[test]
fn path_witness_hits_preserve_score_hints_and_overlay_provenance() {
    let intent = HybridRankingIntent::from_query("runtime config manifest settings");
    let hits = build_hybrid_path_witness_hits_with_intent(
        &[TextMatch {
            match_id: None,
            target_ref: None,
            repository_id: "repo-001".to_owned(),
            path: "Cargo.toml".to_owned(),
            line: 1,
            column: 1,
            excerpt: "[package]".into(),
            witness_score_hint_millis: Some(1750),
            witness_provenance_ids: Some(vec![
                "overlay:entrypoint_surface:config:Cargo.toml".to_owned(),
            ]),
        }],
        &intent,
        "runtime config manifest settings",
    );

    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].raw_score, 1.75);
    assert!(
        hits[0]
            .provenance_ids
            .iter()
            .any(|id| id == "path_witness:Cargo.toml:1:1"),
        "path witness hits must keep the canonical witness provenance marker"
    );
    assert!(
        hits[0]
            .provenance_ids
            .iter()
            .any(|id| id == "overlay:entrypoint_surface:config:Cargo.toml"),
        "path witness hits should append overlay provenance instead of replacing it"
    );
}

#[test]
fn path_relations_include_scip_rows_whether_stored_or_rebuilt() -> FriggResult<()> {
    let root = temp_workspace_root("path-relations-scip-stored-and-rebuilt");
    let paths = ["src/clock.rs", "src/order.rs", "src/user.rs"];
    prepare_workspace(
        &root,
        &[
            ("src/clock.rs", "fn now() { let time = 0; time }\n"),
            ("src/order.rs", "use crate::user::{Role, User};\n"),
            (
                "src/user.rs",
                "pub struct User;\npub struct Role;\nfn id() { let user = 0; user }\n",
            ),
            (
                ".frigg/scip/fixture.json",
                r#"{"documents": [
                    {"relative_path": "src/clock.rs",
                     "occurrences": [{"symbol": "local 0", "range": [0, 15, 19], "symbol_roles": 1},
                                     {"symbol": "local 0", "range": [0, 25, 29]},
                                     {"symbol": "pkg shop/", "range": [0, 0, 2], "symbol_roles": 1},
                                     {"symbol": "scip-go gomod shop 1 shop/", "range": [0, 0, 2], "symbol_roles": 1}],
                     "symbols": [{"symbol": "local 0", "display_name": "time", "kind": "variable"},
                                 {"symbol": "pkg shop/", "display_name": "shop", "kind": "package"},
                                 {"symbol": "scip-go gomod shop 1 shop/", "display_name": "shop", "kind": "package"}]},
                    {"relative_path": "src/user.rs",
                     "occurrences": [{"symbol": "pkg user/User#", "range": [0, 11, 15], "symbol_roles": 1},
                                     {"symbol": "pkg user/Role#", "range": [1, 11, 15], "symbol_roles": 1},
                                     {"symbol": "local 0", "range": [2, 14, 18], "symbol_roles": 1},
                                     {"symbol": "local 0", "range": [2, 24, 28]},
                                     {"symbol": "pkg shop/", "range": [2, 0, 2], "symbol_roles": 1}],
                     "symbols": [{"symbol": "pkg user/User#", "display_name": "User", "kind": "struct"},
                                 {"symbol": "pkg user/Role#", "display_name": "Role", "kind": "struct"},
                                 {"symbol": "local 0", "display_name": "user", "kind": "variable"}]},
                    {"relative_path": "src/order.rs",
                     "occurrences": [{"symbol": "pkg user/User#", "range": [0, 24, 28]},
                                     {"symbol": "pkg user/Role#", "range": [0, 18, 22]},
                                     {"symbol": "pkg shop/", "range": [0, 0, 3]},
                                     {"symbol": "scip-go gomod shop 1 shop/", "range": [0, 0, 3]}]}
                ]}"#,
            ),
        ],
    )?;
    // Trailing blanks make the file 3 MB large. One file may use the whole limit of 8 MB.
    let artifact = root.join(".frigg/scip/fixture.json");
    let mut json = fs::read(&artifact).map_err(FriggError::Io)?;
    json.resize(3 << 20, b' ');
    fs::write(&artifact, json).map_err(FriggError::Io)?;
    seed_manifest_snapshot(&root, "repo-001", "snapshot-001", &paths)?;

    let stored = crate::searcher::retrieval_projection::build_retrieval_projection_bundle(
        "repo-001",
        &root,
        &paths.map(str::to_owned),
        &Default::default(),
    )?
    .0
    .path_relations;
    // Two symbols link two of the files, and still they share one row. `local 0`, a symbol with two
    // defining files and a Go package link none.
    let scip_rows = stored
        .iter()
        .filter(|row| row.evidence_source == "scip")
        .map(|row| (row.src_path.as_str(), row.dst_path.as_str()))
        .collect::<Vec<_>>();
    assert_eq!(scip_rows, [("src/user.rs", "src/order.rs")]);

    // The snapshot has no stored projections, so this load rebuilds the relations.
    let searcher = TextSearcher::new(FriggConfig::from_workspace_roots(vec![root.clone()])?);
    let universe = searcher
        .build_candidate_universe_with_attribution(
            &SearchTextQuery {
                query: String::new(),
                path_regex: None,
                limit: 32,
            },
            &normalize_search_filters(SearchFilters::default())?,
        )
        .universe;
    let rebuilt = searcher
        .projection_store_service
        .load_read_only_path_relation_projections_for_repository(
            &universe.repositories[0],
            "snapshot-001",
        )
        .expect("path relations should be rebuilt");
    assert_eq!(*rebuilt, stored);

    cleanup_workspace(&root);
    Ok(())
}
