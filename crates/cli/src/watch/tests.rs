//! Unit tests for watch scheduler debouncing, refresh coalescing, repository invalidation, and supervisor-driven index cycles.
#![allow(clippy::panic)]

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use notify::event::Flag;
use notify::{Event, EventKind};

use super::scheduler::MAX_RETRY_BACKOFF_EXPONENT;
use super::supervisor::{
    queue_semantic_followup_if_needed,
    reconcile_validated_manifest_cache_after_manifest_fast_success,
};
use super::*;
use crate::indexer::{
    IndexMode, IndexSummary, ManifestStore, index_repository_with_runtime_config,
    index_repository_with_runtime_config_and_dirty_paths,
};
use crate::manifest_validation::{
    ValidatedManifestCandidateCache, latest_validated_manifest_snapshot,
};
use crate::mcp::RuntimeTaskRegistry;
use crate::searcher::{SearchFilters, SearchTextQuery, TextSearcher};
use crate::settings::{
    FriggConfig, RuntimeTransportKind, SemanticRuntimeConfig, SemanticRuntimeCredentials,
    WatchConfig, WatchMode,
};
use crate::storage::{Storage, ensure_provenance_db_parent_dir};
use tokio::time::Instant;

fn temp_workspace_root(test_name: &str) -> PathBuf {
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock should be after unix epoch")
        .as_nanos();
    let root = std::env::temp_dir().join(format!("frigg-watch-{test_name}-{unique}"));
    fs::create_dir_all(root.join(".git")).expect("temp watch workspace git marker should exist");
    root
}

fn cleanup_workspace(path: &Path) {
    if path.exists() {
        fs::remove_dir_all(path).expect("temp watch workspace should be removable");
    }
}

fn test_runtime_task_registry() -> Arc<RwLock<RuntimeTaskRegistry>> {
    Arc::new(RwLock::new(RuntimeTaskRegistry::new()))
}

fn test_validated_manifest_candidate_cache() -> Arc<RwLock<ValidatedManifestCandidateCache>> {
    Arc::new(RwLock::new(ValidatedManifestCandidateCache::default()))
}

fn test_repository_cache_invalidation_log() -> Arc<RwLock<Vec<String>>> {
    Arc::new(RwLock::new(Vec::new()))
}

fn test_repository_cache_invalidation_callback(
    log: Arc<RwLock<Vec<String>>>,
) -> RepositoryCacheInvalidationCallback {
    Arc::new(
        move |repository_id: &str, _change: RepositoryCacheInvalidation<'_>| {
            log.write()
                .expect("test repository cache invalidation log poisoned")
                .push(repository_id.to_owned());
        },
    )
}

fn init_storage(workspace_root: &Path) -> PathBuf {
    let db_path =
        ensure_provenance_db_parent_dir(workspace_root).expect("db path should be creatable");
    Storage::new(&db_path)
        .initialize()
        .expect("storage should initialize");
    db_path
}

fn test_attached_workspace(
    workspace_root: &Path,
    db_path: &Path,
) -> crate::mcp::workspace_registry::AttachedWorkspace {
    crate::mcp::workspace_registry::AttachedWorkspace {
        repository_id: "repo-001".to_owned(),
        runtime_repository_id: "repo-001".to_owned(),
        display_name: workspace_root
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("watch-test-workspace")
            .to_owned(),
        root: workspace_root.to_path_buf(),
        db_path: db_path.to_path_buf(),
    }
}

async fn wait_for_snapshot_id(
    db_path: &Path,
    repository_id: &str,
    timeout: Duration,
) -> Option<String> {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        if let Some(snapshot) = Storage::new(db_path)
            .load_latest_manifest_for_repository(repository_id)
            .expect("latest manifest query should succeed")
        {
            return Some(snapshot.snapshot_id);
        }

        if tokio::time::Instant::now() >= deadline {
            return None;
        }

        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

async fn wait_for_snapshot_id_change(
    db_path: &Path,
    repository_id: &str,
    previous_snapshot_id: &str,
    timeout: Duration,
) -> Option<String> {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        if let Some(snapshot) = Storage::new(db_path)
            .load_latest_manifest_for_repository(repository_id)
            .expect("latest manifest query should succeed")
            && snapshot.snapshot_id != previous_snapshot_id
        {
            return Some(snapshot.snapshot_id);
        }

        if tokio::time::Instant::now() >= deadline {
            return None;
        }

        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

async fn wait_for_repository_invalidation_count(
    log: &Arc<RwLock<Vec<String>>>,
    expected_minimum: usize,
    timeout: Duration,
) -> bool {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        if log
            .read()
            .expect("test repository cache invalidation log poisoned")
            .len()
            >= expected_minimum
        {
            return true;
        }

        if tokio::time::Instant::now() >= deadline {
            return false;
        }

        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

async fn wait_for_active_task_observation(log: &Arc<RwLock<Vec<bool>>>, timeout: Duration) -> bool {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        if log
            .read()
            .expect("active task observation log poisoned")
            .iter()
            .any(|active| *active)
        {
            return true;
        }

        if tokio::time::Instant::now() >= deadline {
            return false;
        }

        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

fn delete_retrieval_projection_family(
    db_path: &Path,
    repository_id: &str,
    snapshot_id: &str,
    family: &str,
) {
    let conn = rusqlite::Connection::open(db_path)
        .expect("test db should open for retrieval projection family deletion");
    conn.execute(
        "DELETE FROM retrieval_projection_head WHERE repository_id = ?1 AND snapshot_id = ?2 AND family = ?3",
        (repository_id, snapshot_id, family),
    )
    .expect("retrieval projection head should delete for test setup");
}

async fn wait_for_retrieval_projection_family(
    db_path: &Path,
    repository_id: &str,
    snapshot_id: &str,
    family: &str,
    timeout: Duration,
) -> bool {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        let storage = Storage::new(db_path);
        if storage
            .load_retrieval_projection_head_for_repository_snapshot_family(
                repository_id,
                snapshot_id,
                family,
            )
            .expect("retrieval projection head query should succeed")
            .is_some()
        {
            return true;
        }

        if tokio::time::Instant::now() >= deadline {
            return false;
        }

        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

#[test]
fn scheduler_queue_snapshot_reports_dual_class_depth_only() {
    let mut scheduler = WatchSchedulerState::new(1);
    let now = Instant::now();
    let debounce = Duration::from_millis(100);

    scheduler.record_path_change(0, PathBuf::from("src/a.rs"), now, debounce);
    let snap = scheduler
        .repository_queue_snapshot("repo-000")
        .expect("snapshot");
    assert!(snap.manifest_fast_pending);
    assert!(!snap.semantic_followup_pending);
    assert_eq!(snap.refresh_queue_depth(), 1);
    assert_eq!(snap.dirty_path_hint_count, 1);
    assert!(
        snap.oldest_pending_age_ms(now + Duration::from_millis(50))
            .is_some()
    );

    let _ = scheduler.mark_started(0, WatchRefreshClass::ManifestFast);
    let inflight = scheduler
        .repository_queue_snapshot("repo-000")
        .expect("snapshot inflight");
    assert!(inflight.manifest_fast_in_flight);
    assert!(!inflight.manifest_fast_pending);
    assert_eq!(inflight.refresh_queue_depth(), 1);
    assert_eq!(
        inflight.dirty_path_hint_count, 1,
        "overlapping dirty path sets must not inflate pending_dirty_path_count"
    );
    assert!(!inflight.semantic_followup_pending);
    assert!(!inflight.semantic_followup_in_flight);
}

#[test]
fn scheduler_debounces_roots_and_serializes_execution() {
    let mut scheduler = WatchSchedulerState::new(2);
    let now = Instant::now();
    let debounce = Duration::from_millis(750);

    scheduler.record_path_change(0, PathBuf::from("one.rs"), now, debounce);
    scheduler.record_path_change(1, PathBuf::from("two.rs"), now, debounce);
    assert_eq!(
        scheduler.next_ready_refresh(now + Duration::from_millis(749)),
        None
    );
    assert_eq!(
        scheduler.next_ready_refresh(now + Duration::from_millis(750)),
        Some(ScheduledRefresh {
            root_idx: 0,
            repository_id: "repo-000".to_owned(),
            class: WatchRefreshClass::ManifestFast,
        })
    );

    let started_paths = scheduler.mark_started(0, WatchRefreshClass::ManifestFast);
    assert_eq!(started_paths, vec![PathBuf::from("one.rs")]);
    assert_eq!(
        scheduler.next_ready_refresh(now + Duration::from_millis(750)),
        None
    );

    scheduler.mark_succeeded(
        0,
        WatchRefreshClass::ManifestFast,
        now + Duration::from_millis(760),
    );
    assert_eq!(
        scheduler.next_ready_refresh(now + Duration::from_millis(760)),
        Some(ScheduledRefresh {
            root_idx: 1,
            repository_id: "repo-001".to_owned(),
            class: WatchRefreshClass::ManifestFast,
        })
    );
}

#[test]
fn scheduler_respects_per_class_concurrency_limits() {
    let mut scheduler = WatchSchedulerState::with_concurrency_limits(3, 2, 1);
    let now = Instant::now();
    let debounce = Duration::from_millis(750);

    scheduler.record_path_change(0, PathBuf::from("one.rs"), now, debounce);
    scheduler.record_path_change(1, PathBuf::from("two.rs"), now, debounce);
    scheduler.record_path_change(2, PathBuf::from("three.rs"), now, debounce);

    let ready_at = now + debounce;
    assert_eq!(
        scheduler.next_ready_refresh(ready_at),
        Some(ScheduledRefresh {
            root_idx: 0,
            repository_id: "repo-000".to_owned(),
            class: WatchRefreshClass::ManifestFast,
        })
    );
    scheduler.mark_started(0, WatchRefreshClass::ManifestFast);
    assert_eq!(
        scheduler.next_ready_refresh(ready_at),
        Some(ScheduledRefresh {
            root_idx: 1,
            repository_id: "repo-001".to_owned(),
            class: WatchRefreshClass::ManifestFast,
        })
    );
    scheduler.mark_started(1, WatchRefreshClass::ManifestFast);
    assert_eq!(
        scheduler.next_ready_refresh(ready_at),
        None,
        "manifest-fast dispatch should stop at its configured class limit"
    );

    scheduler.mark_succeeded(0, WatchRefreshClass::ManifestFast, ready_at);
    assert_eq!(
        scheduler.next_ready_refresh(ready_at),
        Some(ScheduledRefresh {
            root_idx: 2,
            repository_id: "repo-002".to_owned(),
            class: WatchRefreshClass::ManifestFast,
        })
    );
}

#[test]
fn scheduler_respects_semantic_followup_concurrency_limit() {
    let mut scheduler = WatchSchedulerState::with_concurrency_limits(3, 1, 2);
    let now = Instant::now();

    scheduler.enqueue_initial_sync(0, WatchRefreshClass::SemanticFollowup, now);
    scheduler.enqueue_initial_sync(1, WatchRefreshClass::SemanticFollowup, now);
    scheduler.enqueue_initial_sync(2, WatchRefreshClass::SemanticFollowup, now);

    assert_eq!(
        scheduler.next_ready_refresh(now),
        Some(ScheduledRefresh {
            root_idx: 0,
            repository_id: "repo-000".to_owned(),
            class: WatchRefreshClass::SemanticFollowup,
        })
    );
    scheduler.mark_started(0, WatchRefreshClass::SemanticFollowup);
    assert_eq!(
        scheduler.next_ready_refresh(now),
        Some(ScheduledRefresh {
            root_idx: 1,
            repository_id: "repo-001".to_owned(),
            class: WatchRefreshClass::SemanticFollowup,
        })
    );
    scheduler.mark_started(1, WatchRefreshClass::SemanticFollowup);
    assert_eq!(
        scheduler.next_ready_refresh(now),
        None,
        "semantic-followup dispatch should stop at its configured class limit"
    );
}

#[test]
fn scheduler_caps_continuous_manifest_fast_debounce_latency() {
    let mut scheduler = WatchSchedulerState::new(1);
    let now = Instant::now();
    let debounce = Duration::from_millis(100);
    let max_delay = debounce
        .checked_mul(MAX_DEBOUNCE_DELAY_MULTIPLIER)
        .expect("test debounce multiplier should not overflow");

    for (index, offset_ms) in [0, 90, 180, 270, 360, 450].into_iter().enumerate() {
        scheduler.record_path_change(
            0,
            PathBuf::from(format!("change-{index}.rs")),
            now + Duration::from_millis(offset_ms),
            debounce,
        );
    }

    assert_eq!(
        scheduler.next_ready_refresh(now + max_delay - Duration::from_millis(1)),
        None
    );
    assert_eq!(
        scheduler.next_ready_refresh(now + max_delay),
        Some(ScheduledRefresh {
            root_idx: 0,
            repository_id: "repo-000".to_owned(),
            class: WatchRefreshClass::ManifestFast,
        })
    );
}

#[test]
fn scheduler_resets_manifest_fast_debounce_cap_after_refresh_starts() {
    let mut scheduler = WatchSchedulerState::new(1);
    let now = Instant::now();
    let debounce = Duration::from_millis(100);
    let max_delay = debounce
        .checked_mul(MAX_DEBOUNCE_DELAY_MULTIPLIER)
        .expect("test debounce multiplier should not overflow");

    for (index, offset_ms) in [0, 90, 180, 270, 360, 450].into_iter().enumerate() {
        scheduler.record_path_change(
            0,
            PathBuf::from(format!("first-batch-{index}.rs")),
            now + Duration::from_millis(offset_ms),
            debounce,
        );
    }
    assert_eq!(
        scheduler.next_ready_refresh(now + max_delay),
        Some(ScheduledRefresh {
            root_idx: 0,
            repository_id: "repo-000".to_owned(),
            class: WatchRefreshClass::ManifestFast,
        })
    );
    let started_paths = scheduler.mark_started(0, WatchRefreshClass::ManifestFast);
    assert_eq!(started_paths.len(), 6);
    scheduler.mark_succeeded(0, WatchRefreshClass::ManifestFast, now + max_delay);

    let second_batch_at = now + max_delay + Duration::from_millis(50);
    scheduler.record_path_change(
        0,
        PathBuf::from("second-batch.rs"),
        second_batch_at,
        debounce,
    );
    assert_eq!(
        scheduler.next_ready_refresh(second_batch_at + debounce - Duration::from_millis(1)),
        None
    );
    assert_eq!(
        scheduler.next_ready_refresh(second_batch_at + debounce),
        Some(ScheduledRefresh {
            root_idx: 0,
            repository_id: "repo-000".to_owned(),
            class: WatchRefreshClass::ManifestFast,
        })
    );
}

#[test]
fn manifest_fast_success_keeps_dirty_root_when_rerun_is_pending() {
    let mut scheduler = WatchSchedulerState::new(1);
    let now = Instant::now();
    let debounce = Duration::from_millis(750);
    let workspace_root = temp_workspace_root("manifest-fast-stale-trust");
    fs::create_dir_all(&workspace_root).expect("workspace root should be creatable");
    let summary = index_changed_files(&workspace_root, &init_storage(&workspace_root), &[]);
    let cache = test_validated_manifest_candidate_cache();

    scheduler.record_path_change(0, workspace_root.join("a.rs"), now, debounce);
    cache
        .write()
        .expect("validated manifest candidate cache poisoned")
        .mark_dirty_root(&workspace_root);

    let started_paths = scheduler.mark_started(0, WatchRefreshClass::ManifestFast);
    assert_eq!(started_paths, vec![workspace_root.join("a.rs")]);

    scheduler.record_path_change(
        0,
        workspace_root.join("b.rs"),
        now + Duration::from_millis(100),
        debounce,
    );
    assert!(scheduler.root_rerun_requested(0, WatchRefreshClass::ManifestFast));

    scheduler.mark_succeeded(
        0,
        WatchRefreshClass::ManifestFast,
        now + Duration::from_millis(200),
    );
    assert!(scheduler.root_pending(0, WatchRefreshClass::ManifestFast));

    reconcile_validated_manifest_cache_after_manifest_fast_success(
        &scheduler,
        "repo-000",
        &workspace_root,
        &summary,
        &cache,
    );
    assert!(
        cache
            .read()
            .expect("validated manifest candidate cache poisoned")
            .is_dirty_root(&workspace_root),
        "pending rerun must keep validated manifest cache untrusted after manifest_fast success"
    );

    scheduler.mark_started(0, WatchRefreshClass::ManifestFast);
    scheduler.mark_succeeded(
        0,
        WatchRefreshClass::ManifestFast,
        now + Duration::from_millis(1_000),
    );
    assert!(!scheduler.root_pending(0, WatchRefreshClass::ManifestFast));

    reconcile_validated_manifest_cache_after_manifest_fast_success(
        &scheduler,
        "repo-000",
        &workspace_root,
        &summary,
        &cache,
    );
    assert!(
        !cache
            .read()
            .expect("validated manifest candidate cache poisoned")
            .is_dirty_root(&workspace_root),
        "manifest_fast success without pending rerun should clear dirty_root trust guard"
    );

    cleanup_workspace(&workspace_root);
}

fn index_changed_files(root: &Path, db_path: &Path, reported: &[PathBuf]) -> IndexSummary {
    index_repository_with_runtime_config_and_dirty_paths(
        "repo-001",
        root,
        db_path,
        IndexMode::ChangedOnly,
        &SemanticRuntimeConfig::default(),
        &SemanticRuntimeCredentials::default(),
        reported,
    )
    .expect("the index run should succeed")
}

#[test]
fn files_of_an_index_run_count_as_checked_while_every_change_is_reported() {
    let root = temp_workspace_root("index-run-hands-over-files");
    fs::create_dir_all(&root).expect("workspace root should be creatable");
    let file = root.join("a.rs");
    fs::write(&file, "fn one() {}\n").expect("source should be writable");
    let db_path = init_storage(&root);
    let storage = Storage::new(&db_path);
    let cache = test_validated_manifest_candidate_cache();
    let set_watched = |watched| {
        cache
            .write()
            .expect("cache should not be poisoned")
            .set_watched(&root, watched)
    };
    let mut scheduler = WatchSchedulerState::new(1);
    let mut finish_run = |summary: &IndexSummary, edited_meanwhile: bool| {
        let now = Instant::now();
        scheduler.mark_started(0, WatchRefreshClass::ManifestFast);
        if edited_meanwhile {
            scheduler.record_path_change(0, file.clone(), now, Duration::ZERO);
        }
        scheduler.mark_succeeded(0, WatchRefreshClass::ManifestFast, now);
        reconcile_validated_manifest_cache_after_manifest_fast_success(
            &scheduler, "repo-000", &root, summary, &cache,
        );
    };
    // The snapshot that a question may use, and whether it had to list the files for it.
    let question = || {
        let listed_before = cache
            .read()
            .expect("cache should not be poisoned")
            .stats()
            .misses;
        let snapshot = latest_validated_manifest_snapshot(&storage, "repo-001", &root, &cache)
            .expect("the stored files should be readable")
            .map(|snapshot| snapshot.snapshot_id);
        let listed = cache
            .read()
            .expect("cache should not be poisoned")
            .stats()
            .misses
            > listed_before;
        (snapshot, listed)
    };

    set_watched(true);
    let first = index_changed_files(&root, &db_path, &[]);
    finish_run(&first, false);
    assert_eq!(question(), (Some(first.snapshot_id.clone()), false));

    fs::write(&file, "fn two() {}\n").expect("source should be writable");
    let second = index_changed_files(&root, &db_path, std::slice::from_ref(&file));
    assert_ne!(first.snapshot_id, second.snapshot_id);
    fs::write(&file, "fn too() {}\n").expect("source should be writable");
    finish_run(&second, true);
    assert_eq!(question(), (None, false), "the edit during the run counts");

    let third = index_changed_files(&root, &db_path, std::slice::from_ref(&file));
    finish_run(&third, false);
    assert_eq!(question(), (Some(third.snapshot_id), false));

    fs::remove_dir_all(&root).expect("workspace root should be removable");
}

#[cfg(unix)]
#[test]
fn a_new_file_that_cannot_be_read_does_not_make_the_index_outdated() {
    use std::os::unix::fs::PermissionsExt;

    let root = temp_workspace_root("new-file-that-cannot-be-read");
    fs::create_dir_all(&root).expect("workspace root should be creatable");
    let (edited, unreadable) = (root.join("a.rs"), root.join("b.rs"));
    fs::write(&edited, "fn one() {}\n").expect("source should be writable");
    let db_path = init_storage(&root);
    index_changed_files(&root, &db_path, &[]);
    fs::write(&edited, "fn second() {}\n").expect("source should be writable");
    fs::write(&unreadable, "fn third() {}\n").expect("source should be writable");
    let set_mode = |mode| {
        fs::set_permissions(&unreadable, fs::Permissions::from_mode(mode))
            .expect("permissions should be changeable");
    };
    set_mode(0o000);
    if fs::read(&unreadable).is_ok() {
        return cleanup_workspace(&root);
    }

    let storage = Storage::new(&db_path);
    let cache = test_validated_manifest_candidate_cache();
    let repository = WatchedRepository {
        directory: None,
        repository_id: "repo-001".to_owned(),
        storage_repository_id: "repo-001".to_owned(),
        canonical_root: root.canonicalize().ok(),
        root_ignore_matcher: build_root_ignore_matcher(&root),
        root: root.clone(),
        db_path: db_path.clone(),
    };
    let is_outdated = || {
        let status = startup_refresh_status(
            &repository,
            &SemanticRuntimeConfig::default(),
            &SemanticRuntimeCredentials::default(),
            &cache,
        );
        status.expect("the index should be readable").should_refresh
    };
    assert!(is_outdated());
    let run = index_changed_files(&root, &db_path, &[edited, unreadable.clone()]);
    assert_eq!(run.changed_paths, ["a.rs"]);
    assert!(!is_outdated());
    // After a question, the server knows the files of the index.
    let known = latest_validated_manifest_snapshot(&storage, "repo-001", &root, &cache);
    assert!(known.expect("the index should be readable").is_some());
    assert!(!is_outdated());

    set_mode(0o644);
    assert!(is_outdated());
    let run = index_changed_files(&root, &db_path, &[]);
    assert_eq!(run.changed_paths, ["b.rs"]);
    assert!(!is_outdated());
    cleanup_workspace(&root);
}

/// As if the clock was set back after the last index run. The next runs then miss an edit that keeps
/// the size and the time of a file, and only a watcher can report it.
fn set_clock_back(db_path: &Path) {
    let year_2200_ns = 7_258_118_400_000_000_000_i64;
    rusqlite::Connection::open(db_path)
        .and_then(|index| {
            index.execute("UPDATE snapshot SET files_checked_at = ?1", [year_2200_ns])
        })
        .expect("the index should be writable");
}

fn edit_keeping_size_and_time(file: &Path, text: &str) {
    let written_at = fs::metadata(file).and_then(|metadata| metadata.modified());
    fs::write(file, text).expect("source should be writable");
    fs::File::options()
        .write(true)
        .open(file)
        .and_then(|source| source.set_modified(written_at?))
        .expect("the time should be writable");
}

#[test]
fn files_whose_changes_nobody_reported_are_read_after_an_index_run() {
    let root = temp_workspace_root("index-run-after-unreported-edit");
    fs::create_dir_all(&root).expect("workspace root should be creatable");
    let file = root.join("a.rs");
    fs::write(&file, "fn one() {}\n").expect("source should be writable");
    let db_path = init_storage(&root);
    let storage = Storage::new(&db_path);
    let shared = test_validated_manifest_candidate_cache();
    let cache = || shared.write().expect("cache should not be poisoned");
    let question = || {
        latest_validated_manifest_snapshot(&storage, "repo-001", &root, &shared)
            .expect("the stored files should be readable")
    };

    let watcher_was_off = |root: &Path| {
        cache().set_watched(root, false);
        cache().set_watched(root, true);
    };
    let events_were_dropped = |root: &Path| cache().mark_changes_lost(root);
    cache().set_watched(&root, true);
    let check = |lose_changes: &dyn Fn(&Path), text: &str| {
        let before = index_changed_files(&root, &db_path, std::slice::from_ref(&file));
        cache().end_index_run(&root, &before, false);
        assert!(question().is_some());

        set_clock_back(&db_path);
        edit_keeping_size_and_time(&file, text);
        lose_changes(&root);
        let after = index_changed_files(&root, &db_path, &[]);
        assert_eq!(
            before.snapshot_id, after.snapshot_id,
            "the run cannot see it either"
        );
        cache().end_index_run(&root, &after, false);
        assert!(
            question().is_none(),
            "so the next question must read the file"
        );
        let told = index_changed_files(&root, &db_path, std::slice::from_ref(&file));
        assert_ne!(
            after.snapshot_id, told.snapshot_id,
            "a run that is told about the file sees its new text"
        );
    };
    check(&watcher_was_off, "fn two() {}\n");
    check(&events_were_dropped, "fn six() {}\n");

    fs::remove_dir_all(&root).expect("workspace root should be removable");
}

#[test]
fn an_index_run_on_an_index_that_was_put_back_does_not_count_as_checked() {
    let root = temp_workspace_root("index-run-on-older-index");
    fs::create_dir_all(&root).expect("workspace root should be creatable");
    let (file, other) = (root.join("a.rs"), root.join("b.rs"));
    fs::write(&file, "fn one() {}\n").expect("source should be writable");
    let db_path = init_storage(&root);
    let storage = Storage::new(&db_path);
    let shared = test_validated_manifest_candidate_cache();
    let cache = || shared.write().expect("cache should not be poisoned");

    cache().set_watched(&root, true);
    let first = index_changed_files(&root, &db_path, &[]);
    cache().end_index_run(&root, &first, false);
    set_clock_back(&db_path);
    let older_index = fs::read(&db_path).expect("the index should be readable");

    edit_keeping_size_and_time(&file, "fn two() {}\n");
    let second = index_changed_files(&root, &db_path, std::slice::from_ref(&file));
    cache().end_index_run(&root, &second, false);
    assert_ne!(first.snapshot_id, second.snapshot_id);

    fs::write(&db_path, older_index).expect("the index should be writable");
    fs::write(&other, "fn other() {}\n").expect("source should be writable");
    let third = index_changed_files(&root, &db_path, std::slice::from_ref(&other));
    assert_eq!(third.previous_snapshot_id, Some(first.snapshot_id));
    cache().end_index_run(&root, &third, false);
    let snapshot = latest_validated_manifest_snapshot(&storage, "repo-001", &root, &shared)
        .expect("the stored files should be readable");
    assert!(
        snapshot.is_none(),
        "it has the text of a.rs before the edit"
    );

    fs::remove_dir_all(&root).expect("workspace root should be removable");
}

#[test]
fn scheduler_coalesces_rerun_when_event_arrives_in_flight() {
    let mut scheduler = WatchSchedulerState::new(1);
    let now = Instant::now();
    let debounce = Duration::from_millis(750);

    scheduler.record_path_change(0, PathBuf::from("one.rs"), now, debounce);
    let started_paths = scheduler.mark_started(0, WatchRefreshClass::ManifestFast);
    assert_eq!(started_paths, vec![PathBuf::from("one.rs")]);
    scheduler.record_path_change(
        0,
        PathBuf::from("one.rs"),
        now + Duration::from_millis(100),
        debounce,
    );
    assert!(scheduler.root_rerun_requested(0, WatchRefreshClass::ManifestFast));

    scheduler.mark_succeeded(
        0,
        WatchRefreshClass::ManifestFast,
        now + Duration::from_millis(200),
    );
    assert!(scheduler.root_pending(0, WatchRefreshClass::ManifestFast));
    assert_eq!(
        scheduler.next_ready_refresh(now + Duration::from_millis(849)),
        None
    );
    assert_eq!(
        scheduler.next_ready_refresh(now + Duration::from_millis(850)),
        Some(ScheduledRefresh {
            root_idx: 0,
            repository_id: "repo-000".to_owned(),
            class: WatchRefreshClass::ManifestFast,
        })
    );
}

#[test]
fn watch_panic_scheduler_latch_cleared_by_failed_completion() {
    let mut scheduler = WatchSchedulerState::new(1);
    let now = Instant::now();
    let retry = Duration::from_millis(5_000);

    scheduler.enqueue_initial_sync(0, WatchRefreshClass::ManifestFast, now);
    scheduler.mark_started(0, WatchRefreshClass::ManifestFast);
    assert!(
        scheduler.next_ready_refresh(now).is_none(),
        "orphaned in-flight latch should block further dispatch"
    );

    assert_eq!(
        scheduler.mark_failed(0, WatchRefreshClass::ManifestFast, now, retry),
        Some(retry)
    );
    assert!(scheduler.repository_pending(0, WatchRefreshClass::ManifestFast));
    assert_eq!(
        scheduler.next_ready_refresh(now + retry),
        Some(ScheduledRefresh {
            root_idx: 0,
            repository_id: "repo-000".to_owned(),
            class: WatchRefreshClass::ManifestFast,
        })
    );
}

#[test]
fn scheduler_manifest_fast_retry_restores_dirty_paths_after_failure() {
    let mut scheduler = WatchSchedulerState::new(1);
    let now = Instant::now();
    let retry = Duration::from_millis(5_000);
    let debounce = Duration::from_millis(750);
    let changed_path = PathBuf::from("src/a.rs");

    scheduler.record_path_change(0, changed_path.clone(), now, debounce);
    let first_started_paths = scheduler.mark_started(0, WatchRefreshClass::ManifestFast);
    assert_eq!(first_started_paths, vec![changed_path.clone()]);

    assert_eq!(
        scheduler.mark_failed(0, WatchRefreshClass::ManifestFast, now, retry),
        Some(retry)
    );
    assert!(scheduler.repository_pending(0, WatchRefreshClass::ManifestFast));

    let retry_started_paths = scheduler.mark_started(0, WatchRefreshClass::ManifestFast);
    assert_eq!(
        retry_started_paths,
        vec![changed_path],
        "failed manifest-fast retries must still receive the original dirty paths"
    );
}

#[test]
fn scheduler_failure_schedules_retry_without_parallel_restart() {
    let mut scheduler = WatchSchedulerState::new(1);
    let now = Instant::now();
    let retry = Duration::from_millis(5_000);

    scheduler.enqueue_initial_sync(0, WatchRefreshClass::ManifestFast, now);
    let started_paths = scheduler.mark_started(0, WatchRefreshClass::ManifestFast);
    assert!(started_paths.is_empty());
    assert_eq!(
        scheduler.mark_failed(0, WatchRefreshClass::ManifestFast, now, retry),
        Some(retry)
    );
    scheduler.record_path_change(
        0,
        PathBuf::from("retry.rs"),
        now + Duration::from_millis(100),
        Duration::from_millis(750),
    );

    assert_eq!(
        scheduler.next_ready_refresh(now + Duration::from_millis(4_999)),
        None
    );
    assert_eq!(
        scheduler.next_ready_refresh(now + Duration::from_millis(5_000)),
        Some(ScheduledRefresh {
            root_idx: 0,
            repository_id: "repo-000".to_owned(),
            class: WatchRefreshClass::ManifestFast,
        })
    );
}

#[test]
fn scheduler_retry_backoff_grows_and_resets_after_success() {
    let mut scheduler = WatchSchedulerState::new(1);
    let now = Instant::now();
    let retry = Duration::from_millis(5_000);

    scheduler.enqueue_initial_sync(0, WatchRefreshClass::ManifestFast, now);
    scheduler.mark_started(0, WatchRefreshClass::ManifestFast);
    assert_eq!(
        scheduler.mark_failed(0, WatchRefreshClass::ManifestFast, now, retry),
        Some(retry)
    );

    let first_retry_at = now + retry;
    scheduler.mark_started(0, WatchRefreshClass::ManifestFast);
    assert_eq!(
        scheduler.mark_failed(0, WatchRefreshClass::ManifestFast, first_retry_at, retry),
        Some(retry * 2)
    );
    assert_eq!(
        scheduler.next_ready_refresh(first_retry_at + retry * 2 - Duration::from_millis(1)),
        None
    );
    assert_eq!(
        scheduler.next_ready_refresh(first_retry_at + retry * 2),
        Some(ScheduledRefresh {
            root_idx: 0,
            repository_id: "repo-000".to_owned(),
            class: WatchRefreshClass::ManifestFast,
        })
    );

    scheduler.mark_started(0, WatchRefreshClass::ManifestFast);
    scheduler.mark_succeeded(
        0,
        WatchRefreshClass::ManifestFast,
        first_retry_at + retry * 2 + Duration::from_millis(100),
    );
    scheduler.enqueue_initial_sync(
        0,
        WatchRefreshClass::ManifestFast,
        first_retry_at + retry * 2 + Duration::from_millis(100),
    );
    scheduler.mark_started(0, WatchRefreshClass::ManifestFast);
    assert_eq!(
        scheduler.mark_failed(
            0,
            WatchRefreshClass::ManifestFast,
            first_retry_at + retry * 2 + Duration::from_millis(100),
            retry
        ),
        Some(retry),
        "successful refresh should reset the retry backoff streak"
    );
}

#[test]
fn scheduler_retry_backoff_caps_and_blocked_reset_restores_base_delay() {
    let mut scheduler = WatchSchedulerState::new(1);
    let mut failure_at = Instant::now();
    let retry = Duration::from_millis(100);
    let cap_multiplier = 1_u32 << MAX_RETRY_BACKOFF_EXPONENT;
    let cap_delay = retry * cap_multiplier;

    scheduler.enqueue_initial_sync(0, WatchRefreshClass::ManifestFast, failure_at);
    for attempt in 1..=(MAX_RETRY_BACKOFF_EXPONENT + 3) {
        scheduler.mark_started(0, WatchRefreshClass::ManifestFast);
        let expected_delay =
            retry * (1_u32 << attempt.saturating_sub(1).min(MAX_RETRY_BACKOFF_EXPONENT));
        assert_eq!(
            scheduler.mark_failed(0, WatchRefreshClass::ManifestFast, failure_at, retry),
            Some(expected_delay),
            "attempt {attempt} should apply capped exponential backoff"
        );
        failure_at += expected_delay;
    }

    assert_eq!(
        scheduler.mark_failed(0, WatchRefreshClass::ManifestFast, failure_at, retry),
        Some(cap_delay),
        "backoff should stay capped once the max exponent is reached"
    );
    scheduler.mark_blocked(0, WatchRefreshClass::ManifestFast);

    scheduler.enqueue_initial_sync(0, WatchRefreshClass::ManifestFast, failure_at + cap_delay);
    scheduler.mark_started(0, WatchRefreshClass::ManifestFast);
    assert_eq!(
        scheduler.mark_failed(
            0,
            WatchRefreshClass::ManifestFast,
            failure_at + cap_delay,
            retry,
        ),
        Some(retry),
        "blocking a refresh should reset the retry streak"
    );
}

#[test]
fn scheduler_path_change_preserves_failed_semantic_followup_retry() {
    let mut scheduler = WatchSchedulerState::new(1);
    let now = Instant::now();
    let retry = Duration::from_millis(5_000);

    scheduler.enqueue_initial_sync(0, WatchRefreshClass::SemanticFollowup, now);
    scheduler.mark_started(0, WatchRefreshClass::SemanticFollowup);
    assert_eq!(
        scheduler.mark_failed(0, WatchRefreshClass::SemanticFollowup, now, retry),
        Some(retry)
    );
    assert!(scheduler.repository_pending(0, WatchRefreshClass::SemanticFollowup));

    scheduler.record_path_change(
        0,
        PathBuf::from("unrelated.rs"),
        now + Duration::from_millis(100),
        Duration::from_millis(750),
    );
    assert!(
        scheduler.repository_pending(0, WatchRefreshClass::SemanticFollowup),
        "a failed semantic follow-up retry must survive an unrelated path change"
    );
}

#[test]
fn scheduler_path_change_preserves_non_failed_semantic_followup() {
    let mut scheduler = WatchSchedulerState::new(1);
    let now = Instant::now();

    scheduler.enqueue_initial_sync(0, WatchRefreshClass::SemanticFollowup, now);
    assert!(scheduler.repository_pending(0, WatchRefreshClass::SemanticFollowup));

    scheduler.record_path_change(
        0,
        PathBuf::from("changed.rs"),
        now,
        Duration::from_millis(750),
    );
    assert!(
        scheduler.repository_pending(0, WatchRefreshClass::SemanticFollowup),
        "a non-failed pending semantic follow-up should survive a path change"
    );
}

#[test]
fn scheduler_path_change_preserves_pending_semantic_followup_paths() {
    let mut scheduler = WatchSchedulerState::new(1);
    let now = Instant::now();
    let debounce = Duration::from_millis(750);

    scheduler.record_path_change(0, PathBuf::from("one.rs"), now, debounce);
    assert_eq!(
        scheduler.mark_started(0, WatchRefreshClass::ManifestFast),
        vec![PathBuf::from("one.rs")]
    );
    scheduler.mark_succeeded(
        0,
        WatchRefreshClass::ManifestFast,
        now + Duration::from_millis(100),
    );
    scheduler.enqueue_semantic_followup(0, now + Duration::from_millis(100));

    scheduler.record_path_change(
        0,
        PathBuf::from("two.rs"),
        now + Duration::from_millis(200),
        debounce,
    );
    assert!(scheduler.repository_pending(0, WatchRefreshClass::SemanticFollowup));

    assert_eq!(
        scheduler.next_ready_refresh(now + Duration::from_millis(950)),
        Some(ScheduledRefresh {
            root_idx: 0,
            repository_id: "repo-000".to_owned(),
            class: WatchRefreshClass::ManifestFast,
        })
    );
    assert_eq!(
        scheduler.mark_started(0, WatchRefreshClass::ManifestFast),
        vec![PathBuf::from("two.rs")]
    );
    scheduler.mark_succeeded(
        0,
        WatchRefreshClass::ManifestFast,
        now + Duration::from_millis(1_000),
    );

    assert_eq!(
        scheduler.mark_started(0, WatchRefreshClass::SemanticFollowup),
        vec![PathBuf::from("one.rs"), PathBuf::from("two.rs")]
    );
}

#[test]
fn scheduler_passes_only_current_batch_recent_paths_to_started_refresh() {
    let mut scheduler = WatchSchedulerState::new(1);
    let now = Instant::now();
    let debounce = Duration::from_millis(750);

    scheduler.record_path_change(0, PathBuf::from("one.rs"), now, debounce);
    scheduler.record_path_change(0, PathBuf::from("two.rs"), now, debounce);
    let first_started_paths = scheduler.mark_started(0, WatchRefreshClass::ManifestFast);
    assert_eq!(
        first_started_paths,
        vec![PathBuf::from("one.rs"), PathBuf::from("two.rs")]
    );

    scheduler.record_path_change(
        0,
        PathBuf::from("three.rs"),
        now + Duration::from_millis(100),
        debounce,
    );
    scheduler.mark_succeeded(
        0,
        WatchRefreshClass::ManifestFast,
        now + Duration::from_millis(200),
    );
    let second_started_paths = scheduler.mark_started(0, WatchRefreshClass::ManifestFast);
    assert_eq!(second_started_paths, vec![PathBuf::from("three.rs")]);
}

#[test]
fn scheduler_passes_manifest_recent_paths_to_semantic_followup() {
    let mut scheduler = WatchSchedulerState::new(1);
    let now = Instant::now();
    let retry = Duration::from_millis(5_000);
    let debounce = Duration::from_millis(750);

    for path in [
        "path-001.rs",
        "path-002.rs",
        "path-003.rs",
        "path-004.rs",
        "path-005.rs",
    ] {
        scheduler.record_path_change(0, PathBuf::from(path), now, debounce);
    }
    let manifest_paths = scheduler.mark_started(0, WatchRefreshClass::ManifestFast);
    assert_eq!(
        manifest_paths,
        vec![
            PathBuf::from("path-001.rs"),
            PathBuf::from("path-002.rs"),
            PathBuf::from("path-003.rs"),
            PathBuf::from("path-004.rs"),
            PathBuf::from("path-005.rs"),
        ]
    );
    scheduler.mark_succeeded(
        0,
        WatchRefreshClass::ManifestFast,
        now + Duration::from_millis(100),
    );

    scheduler.enqueue_semantic_followup(0, now + Duration::from_millis(100));
    let semantic_paths = scheduler.mark_started(0, WatchRefreshClass::SemanticFollowup);
    assert_eq!(
        semantic_paths,
        vec![
            PathBuf::from("path-001.rs"),
            PathBuf::from("path-002.rs"),
            PathBuf::from("path-003.rs"),
            PathBuf::from("path-004.rs"),
            PathBuf::from("path-005.rs"),
        ]
    );

    assert_eq!(
        scheduler.mark_failed(
            0,
            WatchRefreshClass::SemanticFollowup,
            now + Duration::from_millis(200),
            retry,
        ),
        Some(retry)
    );
    let retry_paths = scheduler.mark_started(0, WatchRefreshClass::SemanticFollowup);
    assert_eq!(
        retry_paths,
        vec![
            PathBuf::from("path-001.rs"),
            PathBuf::from("path-002.rs"),
            PathBuf::from("path-003.rs"),
            PathBuf::from("path-004.rs"),
            PathBuf::from("path-005.rs"),
        ]
    );

    scheduler.mark_succeeded(
        0,
        WatchRefreshClass::SemanticFollowup,
        now + Duration::from_millis(300),
    );
    scheduler.enqueue_semantic_followup(0, now + Duration::from_millis(300));
    assert!(
        scheduler
            .mark_started(0, WatchRefreshClass::SemanticFollowup)
            .is_empty()
    );
}

#[test]
fn an_edit_is_indexed_beside_the_embeddings_and_embedded_after_them() {
    use WatchRefreshClass::{ManifestFast, SemanticFollowup};

    let paths = |names: &[&str]| names.iter().map(PathBuf::from).collect::<Vec<_>>();
    let retry = Duration::from_secs(5);
    let debounce = Duration::from_millis(750);
    // The embeddings end before the index run of the edit, after it, or fail after it.
    for case in ["before", "after", "failed"] {
        let mut scheduler = WatchSchedulerState::new(1);
        let mut now = Instant::now();
        scheduler.record_path_change(0, PathBuf::from("one.rs"), now, debounce);
        scheduler.mark_started(0, ManifestFast);
        scheduler.mark_succeeded(0, ManifestFast, now);
        scheduler.enqueue_semantic_followup(0, now);
        assert_eq!(
            scheduler.mark_started(0, SemanticFollowup),
            paths(&["one.rs"])
        );

        scheduler.record_path_change(0, PathBuf::from("two.rs"), now, debounce);
        now += debounce;
        let ready = scheduler
            .next_ready_refresh(now)
            .expect("the edit waits for the embeddings");
        assert_eq!(ready.class, ManifestFast);
        assert_eq!(scheduler.mark_started(0, ManifestFast), paths(&["two.rs"]));
        assert_eq!(scheduler.next_ready_refresh(now), None, "{case}");

        let expected = if case == "before" {
            scheduler.mark_succeeded(0, SemanticFollowup, now);
            assert_eq!(scheduler.next_ready_refresh(now), None, "{case}");
            scheduler.mark_succeeded(0, ManifestFast, now);
            scheduler.enqueue_semantic_followup(0, now);
            paths(&["two.rs"])
        } else {
            scheduler.mark_succeeded(0, ManifestFast, now);
            scheduler.enqueue_semantic_followup(0, now);
            assert_eq!(scheduler.next_ready_refresh(now), None, "{case}");
            if case == "after" {
                scheduler.mark_succeeded(0, SemanticFollowup, now);
                paths(&["two.rs"])
            } else {
                scheduler.mark_failed(0, SemanticFollowup, now, retry);
                now += retry;
                paths(&["one.rs", "two.rs"])
            }
        };
        let ready = scheduler
            .next_ready_refresh(now)
            .expect("the edit gets no embeddings");
        assert_eq!(ready.class, SemanticFollowup, "{case}");
        assert_eq!(
            scheduler.mark_started(0, SemanticFollowup),
            expected,
            "{case}"
        );
        scheduler.mark_succeeded(0, SemanticFollowup, now);
        assert_eq!(scheduler.next_ready_refresh(now + retry), None, "{case}");
    }
}

#[test]
fn scheduler_allows_manifest_fast_while_other_root_runs_semantic_followup() {
    let mut scheduler = WatchSchedulerState::new(2);
    let now = Instant::now();
    let debounce = Duration::from_millis(750);

    scheduler.enqueue_initial_sync(0, WatchRefreshClass::SemanticFollowup, now);
    scheduler.record_path_change(1, PathBuf::from("two.rs"), now, debounce);

    assert_eq!(
        scheduler.next_ready_refresh(now + Duration::from_millis(750)),
        Some(ScheduledRefresh {
            root_idx: 1,
            repository_id: "repo-001".to_owned(),
            class: WatchRefreshClass::ManifestFast,
        })
    );
    let _ = scheduler.mark_started(0, WatchRefreshClass::SemanticFollowup);
    assert_eq!(
        scheduler.next_ready_refresh(now + Duration::from_millis(750)),
        Some(ScheduledRefresh {
            root_idx: 1,
            repository_id: "repo-001".to_owned(),
            class: WatchRefreshClass::ManifestFast,
        })
    );
}

#[test]
fn watch_runtime_fairness_allows_unrelated_manifest_fast_while_semantic_followup_is_active() {
    let mut scheduler = WatchSchedulerState::new(2);
    let now = Instant::now();
    let debounce = Duration::from_millis(750);

    scheduler.enqueue_initial_sync(0, WatchRefreshClass::SemanticFollowup, now);
    let started_paths = scheduler.mark_started(0, WatchRefreshClass::SemanticFollowup);
    assert!(started_paths.is_empty());

    scheduler.record_path_change(
        0,
        PathBuf::from("root-zero-during-semantic.rs"),
        now + Duration::from_millis(10),
        debounce,
    );
    scheduler.record_path_change(1, PathBuf::from("root-one.rs"), now, debounce);

    assert_eq!(
        scheduler.next_ready_refresh(now + Duration::from_millis(750)),
        Some(ScheduledRefresh {
            root_idx: 1,
            repository_id: "repo-001".to_owned(),
            class: WatchRefreshClass::ManifestFast,
        })
    );
}

#[test]
fn watch_runtime_fairness_noisy_root_rerun_does_not_starve_other_manifest_fast_work() {
    let mut scheduler = WatchSchedulerState::new(2);
    let now = Instant::now();
    let debounce = Duration::from_millis(750);

    scheduler.record_path_change(0, PathBuf::from("root-zero-first.rs"), now, debounce);
    scheduler.record_path_change(
        1,
        PathBuf::from("root-one.rs"),
        now + Duration::from_millis(10),
        debounce,
    );

    assert_eq!(
        scheduler.next_ready_refresh(now + Duration::from_millis(750)),
        Some(ScheduledRefresh {
            root_idx: 0,
            repository_id: "repo-000".to_owned(),
            class: WatchRefreshClass::ManifestFast,
        })
    );
    let started_paths = scheduler.mark_started(0, WatchRefreshClass::ManifestFast);
    assert_eq!(started_paths, vec![PathBuf::from("root-zero-first.rs")]);

    scheduler.record_path_change(
        0,
        PathBuf::from("root-zero-rerun.rs"),
        now + Duration::from_millis(100),
        debounce,
    );
    assert!(scheduler.root_rerun_requested(0, WatchRefreshClass::ManifestFast));

    scheduler.mark_succeeded(
        0,
        WatchRefreshClass::ManifestFast,
        now + Duration::from_millis(200),
    );
    assert!(scheduler.root_pending(0, WatchRefreshClass::ManifestFast));
    assert_eq!(
        scheduler.next_ready_refresh(now + Duration::from_millis(759)),
        None
    );
    assert_eq!(
        scheduler.next_ready_refresh(now + Duration::from_millis(760)),
        Some(ScheduledRefresh {
            root_idx: 1,
            repository_id: "repo-001".to_owned(),
            class: WatchRefreshClass::ManifestFast,
        })
    );
}

#[test]
fn watch_path_filter_ignores_internal_roots_only() {
    let root = PathBuf::from("/tmp/frigg-root");
    let repository = WatchedRepository {
        directory: None,
        repository_id: "repo-001".to_owned(),
        storage_repository_id: "repo-001".to_owned(),
        canonical_root: Some(root.clone()),
        root_ignore_matcher: build_root_ignore_matcher(&root),
        root: root.clone(),
        db_path: root.join(".frigg/storage.sqlite3"),
    };
    assert!(should_ignore_watch_path(
        &repository,
        &root.join(".frigg/storage.sqlite3")
    ));
    assert!(should_ignore_watch_path(
        &repository,
        &root.join(".git/index")
    ));
    assert!(should_ignore_watch_path(
        &repository,
        &root.join("target/debug/app")
    ));
    assert!(should_ignore_watch_path(
        &repository,
        &root.join("index.scip")
    ));
    assert!(should_ignore_watch_path(
        &repository,
        &root.join("output.scip")
    ));
    assert!(should_ignore_watch_path(
        &repository,
        &root.join("scip.index.scip")
    ));
    assert!(should_ignore_watch_path(
        &repository,
        &root.join("rust.scip")
    ));
    assert!(should_ignore_watch_path(
        &repository,
        &root.join(".frigg-index-backup-123.scip")
    ));
    assert!(!should_ignore_watch_path(
        &repository,
        &root.join("src/index.scip")
    ));
    assert!(!should_ignore_watch_path(
        &repository,
        &root.join("src/output.scip")
    ));
    assert!(!should_ignore_watch_path(
        &repository,
        &root.join("src/rust.scip")
    ));
    assert!(!should_ignore_watch_path(
        &repository,
        &root.join("contracts/errors.md")
    ));
    assert!(!should_ignore_watch_path(
        &repository,
        &root.join("crates/cli/src/main.rs")
    ));
}

#[test]
fn watch_path_filter_respects_root_gitignore_rules() {
    let root = temp_workspace_root("watch-gitignore-filter");
    fs::create_dir_all(root.join("contracts")).expect("contracts directory should exist");
    fs::create_dir_all(root.join("src")).expect("src directory should exist");
    fs::write(root.join(".gitignore"), "contracts/\n").expect("gitignore should be writable");
    fs::write(root.join("contracts/errors.md"), "# Errors\n")
        .expect("contract file should be writable");
    fs::write(root.join("src/lib.rs"), "pub fn alpha() {}\n")
        .expect("source file should be writable");

    let repository = WatchedRepository {
        directory: None,
        repository_id: "repo-001".to_owned(),
        storage_repository_id: "repo-001".to_owned(),
        canonical_root: root.canonicalize().ok(),
        root_ignore_matcher: build_root_ignore_matcher(&root),
        root: root.clone(),
        db_path: root.join(".frigg/storage.sqlite3"),
    };

    assert!(should_ignore_watch_path(
        &repository,
        &root.join("contracts/errors.md")
    ));
    assert!(!should_ignore_watch_path(
        &repository,
        &root.join("src/lib.rs")
    ));

    cleanup_workspace(&root);
}

#[test]
fn watch_path_filter_respects_nested_gitignore_rules_and_accepts_rule_edits() {
    let root = temp_workspace_root("watch-nested-gitignore-filter");
    let views = root.join("storage/framework/views");
    fs::create_dir_all(&views).expect("nested views directory should exist");
    let ignore_path = views.join(".gitignore");
    fs::write(&ignore_path, "*\n!.gitignore\n").expect("nested ignore file should be writable");
    let compiled_view = views.join("compiled.php");
    fs::write(&compiled_view, "<?php").expect("compiled view should be writable");

    let repository = WatchedRepository {
        directory: None,
        repository_id: "repo-001".to_owned(),
        storage_repository_id: "repo-001".to_owned(),
        canonical_root: root.canonicalize().ok(),
        root_ignore_matcher: build_root_ignore_matcher(&root),
        root: root.clone(),
        db_path: root.join(".frigg/storage.sqlite3"),
    };

    assert!(should_ignore_watch_path(&repository, &compiled_view));
    assert!(
        !should_ignore_watch_path(&repository, &ignore_path),
        "an ignore-rule edit must reach the watcher so the manifest can reconcile"
    );

    let internal_ignore = root.join(".git/.gitignore");
    fs::write(&internal_ignore, "*").expect("internal ignore fixture should be writable");
    assert!(
        should_ignore_watch_path(&repository, &internal_ignore),
        "an ignore-rule name must not bypass Frigg's hard exclusions"
    );

    cleanup_workspace(&root);
}

#[test]
fn repository_relative_watch_path_accepts_canonical_root_prefix() {
    let repository = WatchedRepository {
        directory: None,
        repository_id: "repo-001".to_owned(),
        storage_repository_id: "repo-001".to_owned(),
        root: PathBuf::from("/var/folders/example/frigg-root"),
        canonical_root: Some(PathBuf::from("/private/var/folders/example/frigg-root")),
        root_ignore_matcher: build_root_ignore_matcher(Path::new(
            "/var/folders/example/frigg-root",
        )),
        db_path: PathBuf::from("/var/folders/example/frigg-root/.frigg/storage.sqlite3"),
    };

    let relative = repository_relative_watch_path(
        &repository,
        Path::new("/private/var/folders/example/frigg-root/src/lib.rs"),
    )
    .expect("canonical-root event path should map back to the repository");
    assert_eq!(relative, PathBuf::from("src/lib.rs"));
}

#[test]
fn latest_manifest_validation_requires_present_fresh_snapshot() {
    let workspace_root = temp_workspace_root("manifest-validity");
    fs::create_dir_all(&workspace_root).expect("workspace root should be creatable");
    let source_path = workspace_root.join("src.rs");
    fs::write(&source_path, "fn alpha() {}\n").expect("source file should be writable");

    let db_path = crate::storage::ensure_provenance_db_parent_dir(&workspace_root)
        .expect("db path should be creatable");
    let store = ManifestStore::new(&db_path);
    store
        .initialize()
        .expect("manifest store should initialize");

    let entries = vec![crate::indexer::FileDigest {
        path: source_path.clone(),
        size_bytes: fs::metadata(&source_path)
            .expect("source metadata should resolve")
            .len(),
        mtime_ns: fs::metadata(&source_path)
            .expect("source metadata should resolve")
            .modified()
            .ok()
            .and_then(crate::manifest_validation::system_time_to_unix_nanos),
        hash_blake3_hex: "abc".to_owned(),
    }];
    store
        .persist_snapshot_manifest("repo-001", "snapshot-test", &entries)
        .expect("snapshot should persist");

    let repository = WatchedRepository {
        directory: None,
        repository_id: "repo-001".to_owned(),
        storage_repository_id: "repo-001".to_owned(),
        canonical_root: workspace_root.canonicalize().ok(),
        root_ignore_matcher: build_root_ignore_matcher(&workspace_root),
        root: workspace_root.clone(),
        db_path: db_path.clone(),
    };
    assert!(latest_manifest_is_valid(&repository).expect("fresh snapshot should validate"));

    fs::write(&source_path, "fn beta() {}\n").expect("source file should be writable");
    assert!(
        !latest_manifest_is_valid(&repository).expect("modified file should invalidate snapshot")
    );

    cleanup_workspace(&workspace_root);
}

#[test]
fn startup_refresh_status_requests_semantic_bootstrap_for_valid_manifest_without_rows() {
    let workspace_root = temp_workspace_root("startup-semantic-bootstrap");
    fs::create_dir_all(&workspace_root).expect("workspace root should be creatable");
    fs::write(workspace_root.join("src.rs"), "pub fn alpha() {}\n")
        .expect("source file should be writable");

    let db_path = init_storage(&workspace_root);
    index_repository_with_runtime_config(
        "repo-001",
        &workspace_root,
        &db_path,
        IndexMode::ChangedOnly,
        &SemanticRuntimeConfig::default(),
        &SemanticRuntimeCredentials::default(),
    )
    .expect("baseline lexical index should succeed");

    let repository = WatchedRepository {
        directory: None,
        repository_id: "repo-001".to_owned(),
        storage_repository_id: "repo-001".to_owned(),
        canonical_root: workspace_root.canonicalize().ok(),
        root_ignore_matcher: build_root_ignore_matcher(&workspace_root),
        root: workspace_root.clone(),
        db_path,
    };
    let status = startup_refresh_status(
        &repository,
        &SemanticRuntimeConfig {
            enabled: true,
            provider: Some(crate::settings::SemanticRuntimeProvider::OpenAi),
            model: None,
            strict_mode: false,
            openai_compat_endpoint: None,
        },
        &SemanticRuntimeCredentials {
            openai_api_key: Some("test-openai-key".to_owned()),
            gemini_api_key: None,
            openai_compat_api_key: None,
        },
        &test_validated_manifest_candidate_cache(),
    )
    .expect("startup refresh status should resolve");
    assert!(status.should_refresh);
    assert_eq!(status.reason, "semantic_snapshot_missing_for_active_model");
    assert_eq!(
        status.refresh_class,
        Some(WatchRefreshClass::SemanticFollowup)
    );

    cleanup_workspace(&workspace_root);
}

#[test]
fn startup_refresh_status_skips_semantic_bootstrap_when_no_eligible_entries_exist() {
    let workspace_root = temp_workspace_root("startup-no-semantic-files");
    fs::create_dir_all(&workspace_root).expect("workspace root should be creatable");
    fs::write(workspace_root.join("notes.bin"), "opaque").expect("fixture file should be writable");

    let db_path = init_storage(&workspace_root);
    index_repository_with_runtime_config(
        "repo-001",
        &workspace_root,
        &db_path,
        IndexMode::ChangedOnly,
        &SemanticRuntimeConfig::default(),
        &SemanticRuntimeCredentials::default(),
    )
    .expect("baseline lexical index should succeed");

    let repository = WatchedRepository {
        directory: None,
        repository_id: "repo-001".to_owned(),
        storage_repository_id: "repo-001".to_owned(),
        canonical_root: workspace_root.canonicalize().ok(),
        root_ignore_matcher: build_root_ignore_matcher(&workspace_root),
        root: workspace_root.clone(),
        db_path,
    };
    let status = startup_refresh_status(
        &repository,
        &SemanticRuntimeConfig {
            enabled: true,
            provider: Some(crate::settings::SemanticRuntimeProvider::OpenAi),
            model: None,
            strict_mode: false,
            openai_compat_endpoint: None,
        },
        &SemanticRuntimeCredentials {
            openai_api_key: Some("test-openai-key".to_owned()),
            gemini_api_key: None,
            openai_compat_api_key: None,
        },
        &test_validated_manifest_candidate_cache(),
    )
    .expect("startup refresh status should resolve");
    assert!(!status.should_refresh);
    assert_eq!(status.reason, "manifest_valid_no_semantic_eligible_entries");
    assert_eq!(status.refresh_class, None);

    cleanup_workspace(&workspace_root);
}

#[test]
fn startup_refresh_status_requests_manifest_refresh_for_missing_retrieval_projection_family() {
    let workspace_root = temp_workspace_root("startup-missing-retrieval-projection-family");
    fs::create_dir_all(&workspace_root).expect("workspace root should be creatable");
    fs::write(
        workspace_root.join("Cargo.toml"),
        "[package]\nname = \"fixture\"\nversion = \"0.1.0\"\n",
    )
    .expect("Cargo manifest should be writable");
    fs::create_dir_all(workspace_root.join("src")).expect("src directory should be creatable");
    fs::write(workspace_root.join("src/main.rs"), "fn main() {}\n")
        .expect("source file should be writable");
    fs::create_dir_all(workspace_root.join("tests")).expect("tests directory should be creatable");
    fs::write(
        workspace_root.join("tests/main_test.rs"),
        "#[test]\nfn main_test() {}\n",
    )
    .expect("test file should be writable");

    let db_path = init_storage(&workspace_root);
    let summary = index_repository_with_runtime_config(
        "repo-001",
        &workspace_root,
        &db_path,
        IndexMode::Full,
        &SemanticRuntimeConfig::default(),
        &SemanticRuntimeCredentials::default(),
    )
    .expect("baseline lexical index should succeed");
    delete_retrieval_projection_family(&db_path, "repo-001", &summary.snapshot_id, "path_relation");

    let repository = WatchedRepository {
        directory: None,
        repository_id: "repo-001".to_owned(),
        storage_repository_id: "repo-001".to_owned(),
        canonical_root: workspace_root.canonicalize().ok(),
        root_ignore_matcher: build_root_ignore_matcher(&workspace_root),
        root: workspace_root.clone(),
        db_path,
    };
    let status = startup_refresh_status(
        &repository,
        &SemanticRuntimeConfig::default(),
        &SemanticRuntimeCredentials::default(),
        &test_validated_manifest_candidate_cache(),
    )
    .expect("startup refresh status should resolve");
    assert!(status.should_refresh);
    assert_eq!(
        status.reason,
        "manifest_snapshot_missing_retrieval_projections"
    );
    assert_eq!(status.snapshot_id, Some(summary.snapshot_id));
    assert_eq!(status.refresh_class, Some(WatchRefreshClass::ManifestFast));

    cleanup_workspace(&workspace_root);
}

#[test]
fn watch_semantic_followup_validation_error_skips_doomed_followup_after_manifest_success() {
    use crate::settings::SemanticRuntimeProvider;

    let now = Instant::now();
    let root = std::path::PathBuf::from("/nonexistent/frigg-watch-semantic-followup-eval");
    let repository = WatchedRepository {
        directory: None,
        repository_id: "repo-001".to_owned(),
        storage_repository_id: "repo-001".to_owned(),
        canonical_root: None,
        root_ignore_matcher: build_root_ignore_matcher(&root),
        root: root.clone(),
        db_path: root.join("frigg.db"),
    };
    let semantic_runtime = SemanticRuntimeConfig {
        enabled: true,
        provider: Some(SemanticRuntimeProvider::OpenAi),
        model: Some("text-embedding-3-small".to_owned()),
        strict_mode: false,
        openai_compat_endpoint: None,
    };
    let credentials = SemanticRuntimeCredentials::default();

    let mut scheduler = WatchSchedulerState::new(0);
    scheduler.add_repository("repo-001");
    queue_semantic_followup_if_needed(
        &repository,
        &mut scheduler,
        now,
        &semantic_runtime,
        &credentials,
        &test_validated_manifest_candidate_cache(),
        &None,
    );

    assert!(
        !scheduler.repository_pending("repo-001", WatchRefreshClass::SemanticFollowup),
        "a semantic follow-up validation failure must not queue doomed work"
    );
}

#[test]
fn maybe_start_watch_runtime_rejects_zero_watch_concurrency_direct_config() {
    let workspace_root = temp_workspace_root("watch-runtime-zero-concurrency");
    fs::create_dir_all(&workspace_root).expect("workspace root should be creatable");

    let mut manifest_fast_config = FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
        .expect("config should load from workspace root");
    manifest_fast_config.watch = WatchConfig {
        mode: WatchMode::On,
        manifest_fast_concurrency: 0,
        ..WatchConfig::default()
    };
    let manifest_fast_error = match maybe_start_watch_runtime(
        &manifest_fast_config,
        RuntimeTransportKind::Stdio,
        test_runtime_task_registry(),
        test_validated_manifest_candidate_cache(),
        None,
    ) {
        Ok(_) => panic!("watch runtime startup should reject zero manifest-fast concurrency"),
        Err(error) => error,
    };
    assert!(
        manifest_fast_error
            .to_string()
            .contains("watch.manifest_fast_concurrency must be greater than zero"),
        "unexpected watch runtime startup error: {manifest_fast_error}"
    );

    let mut semantic_followup_config =
        FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
            .expect("config should load from workspace root");
    semantic_followup_config.watch = WatchConfig {
        mode: WatchMode::On,
        semantic_followup_concurrency: 0,
        ..WatchConfig::default()
    };
    let semantic_followup_error = match maybe_start_watch_runtime(
        &semantic_followup_config,
        RuntimeTransportKind::Stdio,
        test_runtime_task_registry(),
        test_validated_manifest_candidate_cache(),
        None,
    ) {
        Ok(_) => panic!("watch runtime startup should reject zero semantic-followup concurrency"),
        Err(error) => error,
    };
    assert!(
        semantic_followup_error
            .to_string()
            .contains("watch.semantic_followup_concurrency must be greater than zero"),
        "unexpected watch runtime startup error: {semantic_followup_error}"
    );

    cleanup_workspace(&workspace_root);
}

#[tokio::test(flavor = "current_thread")]
async fn watch_runtime_initial_sync_indexes_when_manifest_missing() {
    let workspace_root = temp_workspace_root("initial-sync");
    fs::create_dir_all(&workspace_root).expect("workspace root should be creatable");
    fs::write(workspace_root.join("src.rs"), "fn alpha() {}\n")
        .expect("source file should be writable");

    let db_path = init_storage(&workspace_root);
    let mut config = FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
        .expect("config should load from workspace root");
    config.watch = WatchConfig {
        mode: WatchMode::On,
        debounce_ms: 25,
        retry_ms: 100,
        ..WatchConfig::default()
    };

    let runtime = maybe_start_watch_runtime(
        &config,
        RuntimeTransportKind::Stdio,
        test_runtime_task_registry(),
        test_validated_manifest_candidate_cache(),
        None,
    )
    .expect("watch runtime should start")
    .expect("watch runtime should be enabled");
    runtime
        .acquire_lease(&test_attached_workspace(&workspace_root, &db_path))
        .expect("watch lease should acquire");
    let snapshot_id = wait_for_snapshot_id(&db_path, "repo-001", Duration::from_secs(5))
        .await
        .expect("initial sync should create a manifest snapshot");
    assert!(snapshot_id.starts_with("snapshot-"));

    drop(runtime);
    tokio::time::sleep(Duration::from_millis(25)).await;
    cleanup_workspace(&workspace_root);
}

#[tokio::test(flavor = "current_thread")]
async fn watch_runtime_initial_sync_respects_gitignored_contracts_and_excludes_target() {
    let workspace_root = temp_workspace_root("contracts-visible");
    fs::create_dir_all(workspace_root.join("contracts"))
        .expect("contracts directory should be creatable");
    fs::create_dir_all(workspace_root.join("target/debug"))
        .expect("target directory should be creatable");
    fs::write(workspace_root.join(".gitignore"), "contracts/\n")
        .expect("gitignore should be writable");
    fs::write(workspace_root.join("contracts/errors.md"), "# Errors\n")
        .expect("contract file should be writable");
    fs::write(workspace_root.join("target/debug/app"), "binary")
        .expect("target artifact should be writable");

    let db_path = init_storage(&workspace_root);
    let mut config = FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
        .expect("config should load from workspace root");
    config.watch = WatchConfig {
        mode: WatchMode::On,
        debounce_ms: 25,
        retry_ms: 100,
        ..WatchConfig::default()
    };

    let runtime = maybe_start_watch_runtime(
        &config,
        RuntimeTransportKind::Stdio,
        test_runtime_task_registry(),
        test_validated_manifest_candidate_cache(),
        None,
    )
    .expect("watch runtime should start")
    .expect("watch runtime should be enabled");
    runtime
        .acquire_lease(&test_attached_workspace(&workspace_root, &db_path))
        .expect("watch lease should acquire");
    wait_for_snapshot_id(&db_path, "repo-001", Duration::from_secs(5))
        .await
        .expect("initial sync should create a manifest snapshot");

    let manifest = Storage::new(&db_path)
        .load_latest_manifest_for_repository("repo-001")
        .expect("latest manifest query should succeed")
        .expect("manifest snapshot should exist");
    let paths = manifest
        .entries
        .into_iter()
        .map(|entry| entry.path)
        .collect::<Vec<_>>();
    assert!(
        paths
            .iter()
            .all(|path| !path.ends_with("contracts/errors.md")),
        "gitignored contract path should stay excluded: {paths:?}"
    );
    assert!(
        paths.iter().all(|path| !path.starts_with("target/")),
        "target artifacts must stay excluded: {paths:?}"
    );

    drop(runtime);
    tokio::time::sleep(Duration::from_millis(25)).await;
    cleanup_workspace(&workspace_root);
}

#[tokio::test(flavor = "current_thread")]
async fn watch_runtime_startup_skips_initial_sync_for_valid_manifest() {
    let workspace_root = temp_workspace_root("startup-valid");
    fs::create_dir_all(&workspace_root).expect("workspace root should be creatable");
    fs::write(workspace_root.join("src.rs"), "fn alpha() {}\n")
        .expect("source file should be writable");

    let db_path = init_storage(&workspace_root);
    let summary = index_repository_with_runtime_config(
        "repo-001",
        &workspace_root,
        &db_path,
        IndexMode::ChangedOnly,
        &SemanticRuntimeConfig::default(),
        &SemanticRuntimeCredentials::default(),
    )
    .expect("baseline changed-only index should succeed");

    let mut config = FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
        .expect("config should load from workspace root");
    config.watch = WatchConfig {
        mode: WatchMode::On,
        debounce_ms: 25,
        retry_ms: 100,
        ..WatchConfig::default()
    };

    let runtime = maybe_start_watch_runtime(
        &config,
        RuntimeTransportKind::Stdio,
        test_runtime_task_registry(),
        test_validated_manifest_candidate_cache(),
        None,
    )
    .expect("watch runtime should start")
    .expect("watch runtime should be enabled");
    runtime
        .acquire_lease(&test_attached_workspace(&workspace_root, &db_path))
        .expect("watch lease should acquire");
    tokio::time::sleep(Duration::from_secs(1)).await;

    let latest = Storage::new(&db_path)
        .load_latest_manifest_for_repository("repo-001")
        .expect("latest manifest query should succeed")
        .expect("baseline manifest should exist");
    assert_eq!(latest.snapshot_id, summary.snapshot_id);

    drop(runtime);
    tokio::time::sleep(Duration::from_millis(25)).await;
    cleanup_workspace(&workspace_root);
}

#[tokio::test(flavor = "current_thread")]
async fn watch_runtime_notify_backend_indexes_after_real_file_change() {
    let workspace_root = temp_workspace_root("notify-index");
    fs::create_dir_all(&workspace_root).expect("workspace root should be creatable");
    fs::write(workspace_root.join("src.rs"), "fn alpha() {}\n")
        .expect("source file should be writable");

    let db_path = init_storage(&workspace_root);

    let mut config = FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
        .expect("config should load from workspace root");
    config.watch = WatchConfig {
        mode: WatchMode::On,
        debounce_ms: 25,
        retry_ms: 100,
        ..WatchConfig::default()
    };

    let runtime = maybe_start_watch_runtime(
        &config,
        RuntimeTransportKind::Stdio,
        test_runtime_task_registry(),
        test_validated_manifest_candidate_cache(),
        None,
    )
    .expect("watch runtime should start")
    .expect("watch runtime should be enabled");
    runtime
        .acquire_lease(&test_attached_workspace(&workspace_root, &db_path))
        .expect("watch lease should acquire");

    let initial_snapshot_id = wait_for_snapshot_id(&db_path, "repo-001", Duration::from_secs(10))
        .await
        .expect("initial sync should create a manifest snapshot");

    fs::write(
        workspace_root.join("src.rs"),
        "fn alpha() {}\npub fn watch_notify_beta() {}\n// watch-notify-beta\n",
    )
    .expect("updating an existing source file should trigger notify backend");
    runtime.inject_test_event(Event::new(EventKind::Any).add_path(workspace_root.join("src.rs")));

    let next_snapshot_id = wait_for_snapshot_id_change(
        &db_path,
        "repo-001",
        &initial_snapshot_id,
        Duration::from_secs(10),
    )
    .await;
    let next_snapshot_id =
        next_snapshot_id.expect("watch-triggered index should advance the snapshot id");
    assert_ne!(next_snapshot_id, initial_snapshot_id);

    let searcher = TextSearcher::new(
        FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
            .expect("search config should load from workspace root"),
    );
    let matches = searcher
        .search_literal_with_filters(
            SearchTextQuery {
                query: "watch-notify-beta".to_owned(),
                path_regex: None,
                limit: 5,
            },
            SearchFilters::default(),
        )
        .expect("literal search should succeed after watch-triggered index");
    assert!(
        matches
            .iter()
            .any(|entry| { entry.path == "src.rs" && entry.excerpt.contains("watch-notify-beta") }),
        "query path should observe the post-index file contents: {:?}",
        matches
            .iter()
            .map(|entry| (entry.path.clone(), entry.excerpt.clone()))
            .collect::<Vec<_>>()
    );

    drop(runtime);
    tokio::time::sleep(Duration::from_millis(25)).await;
    cleanup_workspace(&workspace_root);
}

#[tokio::test(flavor = "current_thread")]
async fn a_deleted_index_is_rebuilt_once_while_the_repository_is_open() {
    let root = temp_workspace_root("deleted-index");
    fs::write(root.join("src.rs"), "fn alpha() {}\n").expect("write source");
    let db = init_storage(&root);
    let dir = db.parent().expect("storage directory");
    let mut config = FriggConfig::from_workspace_roots(vec![root.clone()]).expect("config");
    config.watch = WatchConfig {
        mode: WatchMode::On,
        debounce_ms: 50,
        retry_ms: 100,
        ..WatchConfig::default()
    };
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let runtime = maybe_start_watch_runtime_with_reporter(
        &config,
        RuntimeTransportKind::Stdio,
        test_runtime_task_registry(),
        test_validated_manifest_candidate_cache(),
        None,
        Some(Arc::new(move |event| {
            if matches!(
                event,
                WatchEvent::RefreshSucceeded { .. }
                    | WatchEvent::RefreshBlocked { .. }
                    | WatchEvent::RefreshFailed { .. }
            ) {
                let _ = tx.send(event);
            }
        })),
    )
    .expect("watch runtime")
    .expect("watch enabled");
    runtime
        .acquire_lease(&test_attached_workspace(&root, &db))
        .expect("lease");
    let next = async |rx: &mut tokio::sync::mpsc::UnboundedReceiver<WatchEvent>| {
        tokio::time::timeout(Duration::from_secs(10), rx.recv())
            .await
            .expect("index run should finish")
            .expect("watcher still active")
    };
    assert!(matches!(
        next(&mut rx).await,
        WatchEvent::RefreshSucceeded { .. }
    ));
    // A clean checkout can remove the whole directory or just the database.
    for remove_dir in [true, false] {
        if remove_dir {
            fs::remove_dir_all(dir).expect("remove storage directory");
        } else {
            fs::remove_file(&db).expect("remove database");
        }
        assert!(matches!(
            next(&mut rx).await,
            WatchEvent::RefreshSucceeded { .. }
        ));
        assert_eq!(
            Storage::new(&db)
                .sole_repository_id()
                .expect("read repository")
                .as_deref(),
            Some("repo-001")
        );
        let snapshot = Storage::new(&db)
            .load_latest_manifest_for_repository("repo-001")
            .expect("read restored index")
            .expect("restored snapshot");
        assert_eq!(snapshot.entries.len(), 1);
    }

    #[cfg(unix)]
    {
        let old = rusqlite::Connection::open(&db).expect("open old database");
        old.execute_batch(
            "INSERT INTO repository VALUES ('other', 'other', 'other', 'other');
             BEGIN; SELECT * FROM repository;",
        )
        .expect("keep a reader and a committed write in the WAL");
        let wal = db.with_extension("sqlite3-wal");
        let committed = fs::read(&wal).expect("read WAL");
        fs::remove_file(&db).expect("remove database but keep its journal");
        assert!(matches!(
            next(&mut rx).await,
            WatchEvent::RefreshBlocked {
                reason: "no_index",
                ..
            }
        ));
        assert!(!db.exists());
        assert_eq!(fs::read(&wal).expect("WAL still present"), committed);
        drop(old);
        fs::remove_dir_all(dir).expect("remove old journals");
        fs::write(root.join("src.rs"), "fn changed() {}\n").expect("edit source");
        assert!(matches!(
            next(&mut rx).await,
            WatchEvent::RefreshSucceeded { .. }
        ));
    }

    // The parent cannot be created. Removing the obstacle alone must not start a retry.
    fs::remove_dir_all(dir).expect("remove storage directory");
    fs::write(dir, "occupied").expect("occupy storage path");
    assert!(matches!(
        next(&mut rx).await,
        WatchEvent::RefreshBlocked { .. }
    ));
    fs::remove_file(dir).expect("free storage path");
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(rx.is_empty() && !db.exists());
    fs::write(root.join("src.rs"), "fn beta() {}\n").expect("edit source");
    assert!(matches!(
        next(&mut rx).await,
        WatchEvent::RefreshSucceeded { .. }
    ));

    runtime.release_lease("repo-001");
    fs::remove_dir_all(dir).expect("remove closed index");
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(rx.is_empty() && !db.exists());
    cleanup_workspace(&root);
}

/// The changes are not injected, so only the events of the operating system can make it pass.
#[tokio::test(flavor = "current_thread")]
async fn watch_runtime_hears_of_every_kind_of_change_but_not_of_reads() {
    const ALL_FILES: &str = "all files";
    let root = temp_workspace_root("real-events");
    fs::create_dir_all(&root).expect("workspace root should be creatable");
    for name in ["read", "edited", "replaced", "renamed", "deleted"] {
        fs::write(root.join(format!("{name}.rs")), "fn alpha() {}\n")
            .expect("source should be writable");
    }
    let db_path = init_storage(&root);
    let mut config = FriggConfig::from_workspace_roots(vec![root.clone()])
        .expect("config should load from workspace root");
    config.watch = WatchConfig {
        mode: WatchMode::On,
        debounce_ms: 25,
        retry_ms: 100,
        ..WatchConfig::default()
    };
    let reported = Arc::new(RwLock::new(BTreeSet::new()));
    let log = Arc::clone(&reported);
    let runtime = maybe_start_watch_runtime_with_reporter(
        &config,
        RuntimeTransportKind::Stdio,
        test_runtime_task_registry(),
        test_validated_manifest_candidate_cache(),
        None,
        Some(Arc::new(move |event| {
            let path = match event {
                WatchEvent::PathAccepted { path, .. } => path.display().to_string(),
                WatchEvent::NotifyDropped { .. } => ALL_FILES.to_owned(),
                _ => return,
            };
            log.write().expect("log").insert(path);
        })),
    )
    .expect("watch runtime should start")
    .expect("watch runtime should be enabled");
    runtime
        .acquire_lease(&test_attached_workspace(&root, &db_path))
        .expect("watch lease should acquire");
    wait_for_snapshot_id(&db_path, "repo-001", Duration::from_secs(10))
        .await
        .expect("initial sync should create a manifest snapshot");
    // macOS can still report the files written before the watch began.
    tokio::time::sleep(Duration::from_millis(500)).await;
    reported.write().expect("log").clear();

    let source = fs::read_to_string(root.join("read.rs")).expect("source should be readable");
    fs::write(root.join("edited.rs"), format!("{source}fn beta() {{}}\n"))
        .expect("source should be writable");
    fs::write(root.join("replacement.tmp"), "fn beta() {}\n").expect("source should be writable");
    fs::rename(root.join("replacement.tmp"), root.join("replaced.rs")).expect("replace");
    fs::rename(root.join("renamed.rs"), root.join("moved.rs")).expect("rename");
    fs::remove_file(root.join("deleted.rs")).expect("delete");
    fs::create_dir(root.join("added")).expect("create directory");

    let missing = async |expected: &[&'static str]| {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let mut missing = expected.to_vec();
            missing.retain(|path| !reported.read().expect("log").contains(*path));
            if missing.is_empty() || Instant::now() >= deadline {
                return missing;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    };
    let changed = [
        "edited.rs",
        "replaced.rs",
        "renamed.rs",
        "moved.rs",
        "deleted.rs",
        "added",
    ];
    assert_eq!(missing(&changed).await, [""; 0], "changes not reported");
    for path in ["read.rs", ALL_FILES] {
        assert!(!reported.read().expect("log").contains(path), "{path}");
    }

    // What the system reports when its queue was full. It names no path.
    runtime.inject_test_event(Event::new(EventKind::Other).set_flag(Flag::Rescan));
    assert_eq!(missing(&[ALL_FILES]).await, [""; 0], "lost events");

    drop(runtime);
    tokio::time::sleep(Duration::from_millis(25)).await;
    cleanup_workspace(&root);
}

#[tokio::test(flavor = "current_thread")]
async fn a_directory_created_again_is_watched_for_every_lease() {
    let root = temp_workspace_root("created-again");
    let db_path = init_storage(&root);
    let mut config = FriggConfig::from_workspace_roots(vec![root.clone()])
        .expect("config should load from workspace root");
    config.watch.mode = WatchMode::On;
    let reported = Arc::new(RwLock::new(BTreeSet::new()));
    let log = Arc::clone(&reported);
    let runtime = maybe_start_watch_runtime_with_reporter(
        &config,
        RuntimeTransportKind::Stdio,
        test_runtime_task_registry(),
        test_validated_manifest_candidate_cache(),
        None,
        Some(Arc::new(move |event| {
            if let WatchEvent::PathAccepted { path, .. } = event {
                log.write().expect("log").insert(path);
            }
        })),
    )
    .expect("watch runtime should start")
    .expect("watch runtime should be enabled");
    let workspace = test_attached_workspace(&root, &db_path);
    let edit_is_reported = async |name: &str| {
        fs::write(root.join(name), "fn alpha() {}\n").expect("source should be writable");
        let deadline = Instant::now() + Duration::from_secs(10);
        while !reported.read().expect("log").contains(Path::new(name)) {
            if Instant::now() >= deadline {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        true
    };
    let create_again = || {
        fs::remove_dir_all(&root).expect("delete repository");
        fs::create_dir_all(root.join(".git")).expect("create repository again");
    };

    assert!(!runtime.acquire_lease(&workspace).expect("first lease"));
    assert!(!runtime.acquire_lease(&workspace).expect("second lease"));
    assert!(edit_is_reported("before.rs").await);

    create_again();
    assert!(runtime.acquire_lease(&workspace).expect("third lease"));
    assert!(edit_is_reported("new_lease.rs").await);

    fs::remove_dir_all(&root).expect("delete repository");
    runtime
        .renew_lease(&workspace)
        .expect_err("nothing to watch");
    fs::create_dir_all(root.join(".git")).expect("create repository again");
    assert!(runtime.renew_lease(&workspace).expect("renewed lease"));
    assert!(!runtime.renew_lease(&workspace).expect("nothing to renew"));
    assert!(edit_is_reported("renewed_lease.rs").await);

    for remaining in [2, 1] {
        assert_eq!(runtime.release_lease("repo-001"), remaining);
    }
    assert!(edit_is_reported("last_lease.rs").await);
    drop(runtime);
    cleanup_workspace(&root);
}

#[tokio::test(flavor = "current_thread")]
async fn watch_runtime_indexes_every_repository_with_the_same_stored_id() {
    let roots = ["first", "second"].map(|name| {
        let root = temp_workspace_root(&format!("same-stored-id-{name}"));
        fs::create_dir_all(&root).expect("workspace root should be creatable");
        fs::write(root.join("src.rs"), "fn alpha() {}\n").expect("source should be writable");
        root
    });
    let db_paths = roots.each_ref().map(|root| init_storage(root));
    let mut config =
        FriggConfig::from_workspace_roots(roots.to_vec()).expect("config should load from roots");
    config.watch = WatchConfig {
        mode: WatchMode::On,
        debounce_ms: 25,
        retry_ms: 100,
        ..WatchConfig::default()
    };
    let runtime = maybe_start_watch_runtime(
        &config,
        RuntimeTransportKind::Stdio,
        test_runtime_task_registry(),
        test_validated_manifest_candidate_cache(),
        None,
    )
    .expect("watch runtime should start")
    .expect("watch runtime should be enabled");
    let workspaces = [0, 1].map(|index| crate::mcp::workspace_registry::AttachedWorkspace {
        repository_id: format!("public-{index}"),
        ..test_attached_workspace(&roots[index], &db_paths[index])
    });
    for workspace in &workspaces {
        runtime
            .acquire_lease(workspace)
            .expect("watch lease should acquire");
        assert_eq!(
            runtime.lease_status(&workspace.repository_id).lease_count,
            1
        );
    }

    for (workspace, db_path) in workspaces.iter().zip(&db_paths) {
        let initial = wait_for_snapshot_id(db_path, "repo-001", Duration::from_secs(10))
            .await
            .expect("initial sync should create a manifest snapshot");
        let added = workspace.root.join("added.rs");
        fs::write(&added, "pub fn added() {}\n").expect("source should be writable");
        runtime.inject_test_event(Event::new(EventKind::Any).add_path(added));
        wait_for_snapshot_id_change(db_path, "repo-001", &initial, Duration::from_secs(10))
            .await
            .expect("an edit should be indexed in every watched repository");
    }

    assert_eq!(runtime.release_lease("public-0"), 0);
    assert!(runtime.lease_status("public-1").active);

    drop(runtime);
    tokio::time::sleep(Duration::from_millis(25)).await;
    for root in &roots {
        cleanup_workspace(root);
    }
}

#[tokio::test(flavor = "current_thread")]
async fn watch_runtime_invokes_repository_cache_invalidation_callback_for_initial_sync_and_notify()
{
    let workspace_root = temp_workspace_root("notify-cache-invalidation");
    fs::create_dir_all(&workspace_root).expect("workspace root should be creatable");
    fs::write(workspace_root.join("src.rs"), "fn alpha() {}\n")
        .expect("source file should be writable");

    let db_path = init_storage(&workspace_root);
    let mut config = FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
        .expect("config should load from workspace root");
    config.watch = WatchConfig {
        mode: WatchMode::On,
        debounce_ms: 25,
        retry_ms: 100,
        ..WatchConfig::default()
    };

    let invalidation_log = test_repository_cache_invalidation_log();
    let runtime = maybe_start_watch_runtime(
        &config,
        RuntimeTransportKind::Stdio,
        test_runtime_task_registry(),
        test_validated_manifest_candidate_cache(),
        Some(test_repository_cache_invalidation_callback(Arc::clone(
            &invalidation_log,
        ))),
    )
    .expect("watch runtime should start")
    .expect("watch runtime should be enabled");

    let attached_workspace = crate::mcp::workspace_registry::AttachedWorkspace {
        repository_id: "repo-001".to_owned(),
        runtime_repository_id: "repo-001".to_owned(),
        display_name: workspace_root
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("notify-cache-invalidation")
            .to_owned(),
        root: workspace_root.clone(),
        db_path: db_path.clone(),
    };
    runtime
        .acquire_lease(&attached_workspace)
        .expect("watch lease should acquire");

    let initial_snapshot_id = wait_for_snapshot_id(&db_path, "repo-001", Duration::from_secs(10))
        .await
        .expect("initial sync should create a manifest snapshot");
    assert!(
        wait_for_repository_invalidation_count(&invalidation_log, 1, Duration::from_secs(10)).await,
        "initial sync should invalidate repository-scoped caches"
    );

    let initial_count = invalidation_log
        .read()
        .expect("test repository cache invalidation log poisoned")
        .len();
    fs::write(
        workspace_root.join("added.rs"),
        "pub fn watch_notify_cache_invalidation() {}\n",
    )
    .expect("creating a new source file should trigger notify backend");
    runtime.inject_test_event(Event::new(EventKind::Any).add_path(workspace_root.join("added.rs")));

    assert!(
        wait_for_repository_invalidation_count(
            &invalidation_log,
            initial_count + 1,
            Duration::from_secs(10),
        )
        .await,
        "notify-driven dirty or refresh transitions should invalidate repository-scoped caches"
    );

    let notify_count = invalidation_log
        .read()
        .expect("test repository cache invalidation log poisoned")
        .len();
    let next_snapshot_id = wait_for_snapshot_id_change(
        &db_path,
        "repo-001",
        &initial_snapshot_id,
        Duration::from_secs(10),
    )
    .await
    .expect("watch-triggered refresh should advance the snapshot id");
    assert_ne!(next_snapshot_id, initial_snapshot_id);
    assert!(
        wait_for_repository_invalidation_count(
            &invalidation_log,
            notify_count + 1,
            Duration::from_secs(10),
        )
        .await,
        "completed refresh transitions should also invalidate repository-scoped caches"
    );
    assert!(
        invalidation_log
            .read()
            .expect("test repository cache invalidation log poisoned")
            .iter()
            .all(|repository_id| repository_id == "repo-001"),
        "callback should only receive the affected repository id"
    );

    drop(runtime);
    tokio::time::sleep(Duration::from_millis(25)).await;
    cleanup_workspace(&workspace_root);
}

#[tokio::test(flavor = "current_thread")]
async fn watch_runtime_invalidates_repository_cache_before_finishing_refresh_task() {
    let workspace_root = temp_workspace_root("pre-finish-cache-invalidation");
    fs::create_dir_all(&workspace_root).expect("workspace root should be creatable");
    fs::write(workspace_root.join("src.rs"), "fn alpha() {}\n")
        .expect("source file should be writable");

    let db_path = init_storage(&workspace_root);
    let mut config = FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
        .expect("config should load from workspace root");
    config.watch = WatchConfig {
        mode: WatchMode::On,
        debounce_ms: 25,
        retry_ms: 100,
        ..WatchConfig::default()
    };

    let task_registry = test_runtime_task_registry();
    let active_task_observations = Arc::new(RwLock::new(Vec::new()));
    let recorded_observations = Arc::clone(&active_task_observations);
    let callback_task_registry = Arc::clone(&task_registry);
    let stable_repository_id =
        crate::domain::model::stable_repository_id_for_root(&workspace_root).0;
    let callback: RepositoryCacheInvalidationCallback = Arc::new(
        move |repository_id: &str, _change: RepositoryCacheInvalidation<'_>| {
            if repository_id == "repo-001" {
                let task_registry = callback_task_registry
                    .read()
                    .expect("watch runtime task registry poisoned");
                let repository_ids = [repository_id, stable_repository_id.as_str()];
                let active = task_registry.has_active_task_for_any_repository(
                    crate::mcp::types::RuntimeTaskKind::ChangedIndex,
                    &repository_ids,
                );
                recorded_observations
                    .write()
                    .expect("active task observation log poisoned")
                    .push(active);
            }
        },
    );
    let runtime = maybe_start_watch_runtime(
        &config,
        RuntimeTransportKind::Stdio,
        Arc::clone(&task_registry),
        test_validated_manifest_candidate_cache(),
        Some(callback),
    )
    .expect("watch runtime should start")
    .expect("watch runtime should be enabled");

    let attached_workspace = crate::mcp::workspace_registry::AttachedWorkspace {
        repository_id: "repo-001".to_owned(),
        runtime_repository_id: "repo-001".to_owned(),
        display_name: workspace_root
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("pre-finish-cache-invalidation")
            .to_owned(),
        root: workspace_root.clone(),
        db_path: db_path.clone(),
    };
    runtime
        .acquire_lease(&attached_workspace)
        .expect("watch lease should acquire");
    wait_for_snapshot_id(&db_path, "repo-001", Duration::from_secs(10))
        .await
        .expect("initial sync should create a manifest snapshot");

    assert!(
        wait_for_active_task_observation(&active_task_observations, Duration::from_secs(10)).await,
        "watch refresh completion must invalidate response freshness before clearing the active task"
    );

    drop(runtime);
    tokio::time::sleep(Duration::from_millis(25)).await;
    cleanup_workspace(&workspace_root);
}

#[tokio::test(flavor = "current_thread")]
async fn watch_runtime_repairs_missing_retrieval_projection_family_and_invalidates_repository_cache()
 {
    let workspace_root = temp_workspace_root("startup-refreshes-missing-retrieval-projection");
    fs::create_dir_all(&workspace_root).expect("workspace root should be creatable");
    fs::write(
        workspace_root.join("Cargo.toml"),
        "[package]\nname = \"fixture\"\nversion = \"0.1.0\"\n",
    )
    .expect("Cargo manifest should be writable");
    fs::create_dir_all(workspace_root.join("src")).expect("src directory should be creatable");
    fs::write(workspace_root.join("src/main.rs"), "fn main() {}\n")
        .expect("source file should be writable");
    fs::create_dir_all(workspace_root.join("tests")).expect("tests directory should be creatable");
    fs::write(
        workspace_root.join("tests/main_test.rs"),
        "#[test]\nfn main_test() {}\n",
    )
    .expect("test file should be writable");

    let db_path = init_storage(&workspace_root);
    let initial_summary = index_repository_with_runtime_config(
        "repo-001",
        &workspace_root,
        &db_path,
        IndexMode::Full,
        &SemanticRuntimeConfig::default(),
        &SemanticRuntimeCredentials::default(),
    )
    .expect("baseline lexical index should succeed");

    let storage = Storage::new(&db_path);
    assert!(
        !storage
            .load_path_relation_projections_for_repository_snapshot(
                "repo-001",
                &initial_summary.snapshot_id,
            )
            .expect("path relation rows should load")
            .is_empty()
    );

    delete_retrieval_projection_family(
        &db_path,
        "repo-001",
        &initial_summary.snapshot_id,
        "path_relation",
    );
    assert_eq!(
        storage
            .missing_retrieval_projection_families_for_repository_snapshot(
                "repo-001",
                &initial_summary.snapshot_id,
            )
            .expect("missing retrieval projection family query should succeed"),
        vec!["path_relation".to_owned()]
    );

    let mut config = FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
        .expect("config should load from workspace root");
    config.watch = WatchConfig {
        mode: WatchMode::On,
        debounce_ms: 25,
        retry_ms: 100,
        ..WatchConfig::default()
    };

    let invalidation_log = test_repository_cache_invalidation_log();
    let runtime = maybe_start_watch_runtime(
        &config,
        RuntimeTransportKind::Stdio,
        test_runtime_task_registry(),
        test_validated_manifest_candidate_cache(),
        Some(test_repository_cache_invalidation_callback(Arc::clone(
            &invalidation_log,
        ))),
    )
    .expect("watch runtime should start")
    .expect("watch runtime should be enabled");

    let attached_workspace = crate::mcp::workspace_registry::AttachedWorkspace {
        repository_id: "repo-001".to_owned(),
        runtime_repository_id: "repo-001".to_owned(),
        display_name: workspace_root
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("startup-refreshes-missing-retrieval-projection")
            .to_owned(),
        root: workspace_root.clone(),
        db_path: db_path.clone(),
    };
    runtime
        .acquire_lease(&attached_workspace)
        .expect("watch lease should acquire");

    assert!(
        wait_for_retrieval_projection_family(
            &db_path,
            "repo-001",
            &initial_summary.snapshot_id,
            "path_relation",
            Duration::from_secs(10),
        )
        .await,
        "startup refresh should restore the missing retrieval projection head"
    );
    assert!(
        wait_for_repository_invalidation_count(&invalidation_log, 1, Duration::from_secs(10)).await,
        "startup refresh completion should invalidate repository-scoped caches"
    );

    let refreshed_snapshot_id = wait_for_snapshot_id(&db_path, "repo-001", Duration::from_secs(5))
        .await
        .expect("latest manifest snapshot should remain visible");
    assert_eq!(refreshed_snapshot_id, initial_summary.snapshot_id);
    assert!(
        !storage
            .load_path_relation_projections_for_repository_snapshot(
                "repo-001",
                &initial_summary.snapshot_id,
            )
            .expect("restored path relation rows should load")
            .is_empty()
    );
    assert!(
        storage
            .missing_retrieval_projection_families_for_repository_snapshot(
                "repo-001",
                &initial_summary.snapshot_id,
            )
            .expect("missing retrieval projection family query should succeed")
            .is_empty()
    );
    assert!(
        invalidation_log
            .read()
            .expect("test repository cache invalidation log poisoned")
            .iter()
            .all(|repository_id| repository_id == "repo-001"),
        "callback should only receive the affected repository id"
    );

    drop(runtime);
    tokio::time::sleep(Duration::from_millis(25)).await;
    cleanup_workspace(&workspace_root);
}
