//! SCIP freshness across index runs when source edits, persisted artifacts, and the
//! running server's cached graphs change independently.

use super::*;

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
