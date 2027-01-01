//! Per-language isolation of built-in SCIP indexes when a resolver fails, exceeds its
//! memory budget, or yields to an external index.

use super::*;
use crate::mcp::server::precise_graph::LOWER_LIMITS;
use crate::mcp::types::WorkspaceParams;

/// The toy language has no external tool, root manifest, or corpus symbols.
#[test]
fn every_language_that_frigg_resolves_has_an_index_of_its_own() {
    // Match the plan's canonical path even when the macOS temp directory is a symlink.
    let workspace_root = temp_workspace_root("own-indexes")
        .canonicalize()
        .expect("workspace root should canonicalize");
    let bin_dir = temp_workspace_root("own-indexes-bin");
    let write = |path: &str, contents: &str| {
        let path = workspace_root.join(path);
        fs::create_dir_all(path.parent().expect("the file has a parent"))
            .expect("failed to create fixture directory");
        fs::write(path, contents).expect("failed to write fixture");
    };
    write("Cargo.toml", "[package]\nname = \"demo\"\n");
    write("src/lib.rs", "pub fn run() {}\n");
    write("toys/one.toy", "type One\n  two : One\n");
    let app = "use one\nstart() : One\n  do start().two\n  do missing.two\n";
    write("toys/app.toy", app);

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
        let generate = |changed: &[&str]| {
            let changed = changed.iter().map(|path| (*path).to_owned());
            let changed = changed.collect::<Vec<_>>();
            let run = generate_for_command_line(&server, repository_id, &changed).generators;
            let results = run.into_iter().map(|item| {
                assert_eq!(
                    item.summary.artifact_path.as_ref(),
                    Some(&item.expected_output_path)
                );
                let detail = item.summary.detail.unwrap_or_default();
                format!("{} {detail}", item.generator_id)
            });
            results.collect::<Vec<_>>()
        };
        let load = || {
            let corpora = server.collect_repository_symbol_corpora(Some(repository_id));
            let corpus = corpora.expect("symbol corpus should build").remove(0);
            server
                .precise_graph_for_corpus(&corpus, server.find_references_resource_budgets())
                .expect("SCIP data should load")
        };
        let states = || {
            ["rust", "toy"].map(|language| {
                let sources = workspace_root.join(".frigg").join(language);
                fs::read_to_string(sources.join("index.sources")).unwrap_or_default()
            })
        };

        let toy_index = workspace_root.join(".frigg/toy/index.scip");
        let begun = server.begin_precise_generation(repository_id, &[], &[], None, 1);
        let plan = begun.expect("there should be a plan").plan();
        let mut planned = plan.generators.into_iter();
        let planned = planned.find(|item| item.generator_id == "toy");
        assert_eq!(
            planned.map(|item| item.expected_output_path),
            Some(toy_index.display().to_string())
        );
        let all = [
            "rust files=1 read=2 resolved=1",
            "toy files=2 read=2 resolved=2",
        ];
        assert_eq!(generate(&[]), all);
        assert!(generate(&[]).is_empty());
        assert!(generate(&["toys/one.toy", "src/lib.rs"]).is_empty());
        let first = load();
        let [_, rust, toy] = first.parts.as_slice() else {
            panic!("each index should be a part of its own");
        };
        let two = |graph: &crate::graph::SymbolGraph, line: usize| {
            let path = "toys/app.toy";
            let mut target = graph.precise_symbols_at_location(repository_id, path, line, Some(14));
            let target = target.pop().expect("the name should be linked");
            let definitions = graph.precise_definitions_for_symbol(repository_id, &target.symbol);
            let places = definitions.into_iter().map(|place| place.path);
            let open = graph.open_places_with_name_of(repository_id, &target);
            (places.collect::<Vec<_>>(), open)
        };
        // The unknown receiver in `missing.two` leaves one possible use unresolved.
        let answer = (vec!["toys/one.toy".to_owned()], Some(1));
        assert_eq!(two(&first.graph, 3), answer);

        // The watcher should rebuild only the edited language without waiting for a request.
        let before = states();
        let report = server.repository_cache_invalidation_callback();
        write("toys/app.toy", &format!("\n{app}"));
        // Duplicate notifications can arrive mid-run.
        for paths in [["src/lib.rs"], ["toys/app.toy"], ["toys/app.toy"]] {
            let paths = paths.map(str::to_owned);
            report(
                repository_id,
                RepositoryCacheInvalidation::FilesChanged(&paths),
            );
        }
        for _ in 0..400 {
            let [_, toy] = states();
            if !toy.is_empty() && toy != before[1] {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        assert_eq!(states()[0], before[0]);
        // A cached repository should prewarm the replacement graph.
        let is_loaded = || {
            let loaded = server.cached_precise_graph(repository_id, &workspace_root);
            loaded.is_some()
        };
        for _ in 0..400 {
            if is_loaded() {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        assert!(is_loaded());
        let second = load();
        assert!(Arc::ptr_eq(&second.parts[1], rust));
        assert!(!Arc::ptr_eq(&second.parts[2], toy));
        assert_eq!(two(&second.graph, 4), answer);

        let runs = || {
            for _ in 0..400 {
                let registry = server.runtime_state.runtime_task_registry.read();
                let registry = registry.expect("runtime task registry should not be poisoned");
                let kind = RuntimeTaskKind::PreciseGenerate;
                if !registry.has_active_task_for_repository(kind, repository_id) {
                    let mut tasks = registry.recent_tasks();
                    tasks.retain(|task| task.kind == kind);
                    let tasks = tasks.into_iter().map(|task| (task.task_id, task.status));
                    return tasks.collect::<Vec<_>>();
                }
                drop(registry);
                std::thread::sleep(Duration::from_millis(25));
            }
            panic!("the run should have ended");
        };

        // A watcher edit must not repopulate a released cache.
        server.take_cached_precise_graph(repository_id);
        let before = states();
        write("toys/app.toy", &format!("\n\n{app}"));
        let paths = ["toys/app.toy".to_owned()];
        report(
            repository_id,
            RepositoryCacheInvalidation::FilesChanged(&paths),
        );
        for _ in 0..400 {
            if states()[1] != before[1] {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        runs();
        std::thread::sleep(Duration::from_millis(200));
        assert!(!is_loaded());

        // User-provided SCIP takes precedence even without a configured external generator.
        let place = serde_json::json!({"symbol": "other . . . app/", "range": [0, 0, 3]});
        let document = serde_json::json!({"relative_path": "toys/app.toy", "occurrences": [place]});
        let other = serde_json::json!({ "documents": [document] }).to_string();
        write(".frigg/scip/other.json", &other);
        write("toys/app.toy", app);
        write("src/lib.rs", "\npub fn run() {}\n");
        assert_eq!(load().parts.len(), 1);
        for _ in 0..400 {
            if load().parts.len() == 2 {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        // Wait for any queued recheck before testing CLI generation.
        runs();
        assert!(generate(&[]).is_empty());
        fs::remove_file(workspace_root.join(".frigg/scip/other.json"))
            .expect("failed to remove an index");
        // Removing the external artifact exposes the stale toy index even on a Rust-only delta.
        let renewed = ["toy files=2 read=1 resolved=1"];
        assert_eq!(generate(&["src/lib.rs"]), renewed);
        assert!(generate(&["toys/app.toy"]).is_empty());
        assert_eq!(load().parts.len(), 3);

        // A failed integrity check should trigger a rebuild on the next request.
        let mut damaged = fs::read(&toy_index).expect("there should be an index");
        let end = damaged.len();
        damaged[end - 20] ^= 1;
        fs::write(&toy_index, damaged).expect("failed to damage the index");
        // Disk corruption does not affect documents already loaded into memory.
        assert_eq!(load().ingest_stats.artifacts_failed, 0);
        server.take_cached_precise_graph(repository_id);
        assert_eq!(load().ingest_stats.artifacts_failed, 1);
        for _ in 0..400 {
            if load().parts.len() == 3 {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        assert_eq!(load().ingest_stats.artifacts_ingested, 2);
        assert_eq!(two(&load().graph, 3), answer);

        // Retry a failed write after an edit, not on every request.
        let in_the_way = workspace_root.join(".frigg/toy-index.state.unfinished");
        let report_edit = || {
            let paths = ["toys/app.toy".to_owned()];
            report(
                repository_id,
                RepositoryCacheInvalidation::FilesChanged(&paths),
            );
        };
        // Bounded task history can evict earlier runs.
        let last_run = || runs().into_iter().next();
        let mut failures = BTreeSet::new();
        let mut expect_one_failure = || {
            assert_eq!(load().parts.len(), 2);
            let last = last_run();
            let earlier = failures.len();
            let failed = runs()
                .into_iter()
                .filter(|run| run.1 == RuntimeTaskStatus::Failed);
            failures.extend(failed.map(|run| run.0));
            assert_eq!(failures.len(), earlier + 1);
            assert_eq!(load().parts.len(), 2);
            assert!(load().ingest_stats.being_written.is_empty());
            assert_eq!(last_run(), last);
        };
        let expect_success = || {
            let before = last_run();
            report_edit();
            assert_ne!(last_run(), before);
            assert_eq!(load().parts.len(), 3);
        };
        let expect_success_without_a_watcher = || {
            assert_eq!(load().parts.len(), 2);
            runs();
            assert_eq!(load().parts.len(), 3);
        };
        fs::create_dir(&in_the_way).expect("failed to create a directory");
        write("toys/app.toy", &format!("\n{app}"));
        expect_one_failure();
        fs::remove_dir(&in_the_way).expect("failed to remove a directory");
        expect_success();

        // Isolate resolver panics for request, watcher, and CLI generation paths.
        let broken = |line: &str| write("toys/app.toy", &format!("{app}{line}\npanic\n"));
        broken("");
        expect_one_failure();
        write("toys/app.toy", &format!("{app}more()\n"));
        expect_success_without_a_watcher();
        // A request can race with the watcher or arrive after the failure.
        for (line, is_over) in [("more()", false), ("again()", true)] {
            broken(line);
            report_edit();
            if is_over {
                runs();
            }
            expect_one_failure();
        }
        for threads in [1, 2] {
            broken(&format!("more{threads}()"));
            let changed = ["toys/app.toy".to_owned()];
            let begun =
                server.begin_precise_generation(repository_id, &changed, &[], None, threads);
            let begun = begun.expect("the generation should begin");
            let run = server.finish_precise_generation(begun).generators;
            let [toy] = run.as_slice() else {
                panic!("only one language should have work");
            };
            let class = crate::mcp::types::WorkspacePreciseFailureClass::ToolPanic;
            assert_eq!(toy.summary.failure_class, Some(class));
        }
        write("toys/app.toy", app);
        expect_success();

        // Disabling a generator also hides its existing index.
        write(
            ".frigg/precise.json",
            r#"{"precise": {"disabled_generators": ["toy"]}}"#,
        );
        assert_eq!(load().parts.len(), 2);
    });

    let _ = fs::remove_dir_all(workspace_root);
    let _ = fs::remove_dir_all(bin_dir);
}

/// The listing stays unchanged with a targeted watcher report, a full report, or no report.
#[test]
fn an_own_index_is_outdated_after_an_edit_that_keeps_size_and_date() {
    let workspace_root = temp_workspace_root("own-index-same-date");
    let bin_dir = temp_workspace_root("own-index-same-date-bin");
    let app = workspace_root.join("app.toy");
    let lines = ["  do start().two\n", "  do missing.two\n"];
    let known_first = format!("use one\nstart() : One\n{}{}", lines[0], lines[1]);
    let known_last = format!("use one\nstart() : One\n{}{}", lines[1], lines[0]);
    fs::create_dir_all(&workspace_root).expect("failed to create the workspace");
    fs::write(workspace_root.join("one.toy"), "type One\n  two : One\n")
        .expect("failed to write fixture");

    let runtime = tokio::runtime::Runtime::new().expect("a runtime should start");
    let _runtime = runtime.enter();
    let edited = ["app.toy".to_owned()];
    let named = RepositoryCacheInvalidation::FilesChanged(&edited);
    let unknown = RepositoryCacheInvalidation::Unknown;
    with_fake_precise_generator_path(&bin_dir, || {
        for change in [Some(named), Some(unknown), None] {
            fs::write(&app, &known_first).expect("failed to write fixture");
            let written = fs::metadata(&app).and_then(|found| found.modified());
            let written = written.expect("the file has a date");
            let mut config = FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
                .expect("workspace root must produce valid config");
            config.watch.mode = WatchMode::On;
            let server = FriggMcpServer::new(config.clone());
            if change.is_some() {
                // Suppress automatic notifications so only the simulated report reaches the server.
                let watcher = maybe_start_watch_runtime(
                    &config,
                    RuntimeTransportKind::Stdio,
                    Arc::new(RwLock::new(RuntimeTaskRegistry::new())),
                    Arc::new(RwLock::new(ValidatedManifestCandidateCache::default())),
                    None,
                );
                let watcher = watcher.expect("the watcher should start");
                server.set_watch_runtime(watcher.map(Arc::new));
            }
            let workspace = server.known_workspaces().remove(0);
            server
                .adopt_workspace(&workspace, true)
                .expect("server should adopt known workspace");
            let repository_id = &workspace.repository_id;
            if change.is_none() {
                let database = crate::storage::ensure_provenance_db_parent_dir(&workspace_root)
                    .expect("storage path should resolve");
                Storage::new(&database)
                    .initialize()
                    .expect("storage should initialize");
                crate::indexer::index_repository_with_runtime_config(
                    &workspace.runtime_repository_id,
                    &workspace.root,
                    &database,
                    IndexMode::Full,
                    &SemanticRuntimeConfig::default(),
                    &SemanticRuntimeCredentials::default(),
                )
                .expect("index should succeed");
            }
            generate_for_command_line(&server, repository_id, &[]);
            let known = || {
                let corpora = server.collect_repository_symbol_corpora(Some(repository_id));
                let corpus = corpora.expect("symbol corpus should build").remove(0);
                let graph = server
                    .precise_graph_for_corpus(&corpus, server.find_references_resource_budgets())
                    .expect("SCIP data should load");
                let symbol = |line| {
                    let graph = &graph.graph;
                    graph.precise_symbols_at_location(repository_id, "app.toy", line, Some(14))
                };
                let mut lines = vec![3, 4];
                lines.retain(|line| !symbol(*line).is_empty());
                lines
            };
            assert_eq!(known(), [3]);

            fs::write(&app, &known_last).expect("failed to edit fixture");
            let file = fs::File::options().write(true).open(&app);
            file.and_then(|file| file.set_modified(written))
                .expect("the date should be restorable");
            if let Some(change) = change {
                server.repository_cache_invalidation_callback()(repository_id, change);
            }
            let mut answer = known();
            for _ in 0..400 {
                if !answer.is_empty() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(25));
                answer = known();
            }
            assert_eq!(answer, [4], "{change:?}");
            server.set_watch_runtime(None);
        }
    });

    let _ = fs::remove_dir_all(workspace_root);
    let _ = fs::remove_dir_all(bin_dir);
}

/// Set the budget to the JVM resolver's exact estimate for the initial fixture.
#[test]
fn a_language_with_too_many_sources_is_left_out_until_there_are_fewer() {
    let workspace_root = temp_workspace_root("too-large")
        .canonicalize()
        .expect("workspace root should canonicalize");
    let bin_dir = temp_workspace_root("too-large-bin");
    let shape = "interface Shape {\n    int area();\n    int edges();\n}\n";
    let circle = "class Circle implements Shape {\n    public int area() { return 3; }\n    \
                  public int edges() { return 0; }\n    int twice(Shape other) { return other.area(); }\n}\n";
    let write = |path: &str, text: &str| {
        let path = workspace_root.join(path);
        fs::create_dir_all(path.parent().expect("a file is in a directory"))
            .expect("failed to create a directory");
        fs::write(path, text).expect("failed to write fixture");
    };
    write("Cargo.toml", "[package]\nname = \"demo\"\n");
    write("src/lib.rs", "pub fn run() {}\npub fn edges() { run() }\n");
    write("Shape.java", shape);
    write("Circle.java", circle);
    let java = crate::languages::resolver_named("jvm").expect("there is a resolver");
    let limit = java.peak_memory(&mut [shape, circle].iter().map(|text| text.len() as u64));
    LOWER_LIMITS
        .lock()
        .expect("no test should panic with the lock")
        .insert(workspace_root.clone(), limit);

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
        // The registry can evict a completed task before the test reads its ID.
        let last_run = || {
            for _ in 0..400 {
                let registry = server.runtime_state.runtime_task_registry.read();
                let registry = registry.expect("runtime task registry should not be poisoned");
                let kind = RuntimeTaskKind::PreciseGenerate;
                if !registry.has_active_task_for_repository(kind, repository_id) {
                    let mut tasks = registry.recent_tasks().into_iter();
                    return tasks
                        .find(|task| task.kind == kind)
                        .map(|task| task.task_id);
                }
                drop(registry);
                std::thread::sleep(Duration::from_millis(25));
            }
            panic!("the run should have ended");
        };
        let edit = |path: &str, text: Option<&str>| {
            match text {
                Some(text) => write(path, text),
                None => fs::remove_file(workspace_root.join(path)).expect("the file exists"),
            }
            let paths = [path.to_owned()];
            server.repository_cache_invalidation_callback()(
                repository_id,
                RepositoryCacheInvalidation::FilesChanged(&paths),
            );
        };
        let runtime = tokio::runtime::Runtime::new().expect("runtime should start");
        let open = || {
            let params = WorkspaceParams {
                path: Some(workspace_root.display().to_string()),
                resolve_mode: Some(WorkspaceResolveMode::Direct),
                ..WorkspaceParams::default()
            };
            let answer = runtime.block_on(server.workspace(Parameters(params)));
            last_run();
            answer.expect("the workspace should open").0
        };
        let left_out = || {
            let params = Parameters(WorkspaceParams::default());
            let answer = runtime.block_on(server.workspace(params));
            answer.expect("there should be a status").0.precise_left_out
        };
        let index = workspace_root.join(".frigg/jvm/index.scip");
        // Check both a known use of `area` and a conclusive absence of uses for `edges`.
        let use_of_area = column_of(circle, 4, "area");
        let questions = [("Circle.java", 4, use_of_area), ("Shape.java", 3, 9)];
        let questions = questions
            .map(|(path, line, column)| json!({"path": path, "line": line, "column": column}));
        let expect_precise = || {
            assert!(index.is_file());
            for question in &questions {
                for (tool, answer) in navigation_answers(&server, question) {
                    assert_eq!(answer["mode"], "precise", "{tool} {question}: {answer}");
                }
            }
            assert_eq!(left_out(), None);
        };
        let expect_heuristic = || {
            for question in &questions {
                for (tool, answer) in navigation_answers(&server, question) {
                    let context = format!("{tool} {question}: {answer}");
                    assert_eq!(answer["mode"], "heuristic_no_precise", "{context}");
                    assert_eq!(answer["completeness"]["complete"], false, "{context}");
                    assert!(!answer.to_string().contains("Trust this zero"), "{context}");
                    assert!(!answer.to_string().contains("still writing"), "{context}");
                }
            }
            let rust = json!({"path": "src/lib.rs", "line": 2, "column": 20});
            let (_, answer) = navigation_answers(&server, &rust).remove(0);
            assert_eq!(answer["mode"], "precise", "Rust has its index: {answer}");
        };
        let expect_left_out = || {
            expect_heuristic();
            let reason = left_out().expect("the status should say why");
            assert!(reason.starts_with("Frigg makes no precise index of Java and Kotlin here"));
            assert!(reason.contains("`.frigg/scip/`"), "{reason}");
            let summary = server.workspace_precise_summary_for_workspace(&workspace, None);
            let generators = server.workspace_precise_generator_summaries(&workspace);
            let mut generators = generators.into_iter();
            let kotlin = generators.find(|found| found.language.as_deref() == Some("kotlin"));
            let kotlin = kotlin.expect("the generator should be listed");
            assert_eq!(kotlin.state, WorkspacePreciseGeneratorState::Unsupported);
            assert_eq!(kotlin.reason, Some(reason));
            assert_eq!(summary.failure_class, None);
            assert!(!index.exists());
        };

        open();
        expect_precise();

        // At the limit, generation must evict and prewarm only the JVM graph.
        let loaded = || server.cached_precise_graph(repository_id, &workspace_root);
        let before = loaded().expect("the questions loaded it");
        edit("Circle.java", Some(&circle.replace('3', "4")));
        last_run();
        for _ in 0..400 {
            if loaded().is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        let after = loaded().expect("the next version should be loaded");
        let is_kept = |part: usize| Arc::ptr_eq(&before.parts[part], &after.parts[part]);
        assert_eq!([0, 1, 2].map(is_kept), [true, true, false]);
        drop((before, after));
        expect_precise();

        // One extra byte triggers index removal without repeated rebuilds.
        edit("Circle.java", Some(&format!("{circle}\n")));
        expect_heuristic();
        let run = last_run();
        expect_left_out();
        for text in [format!("{circle}\n\n"), format!("{circle}\n\n\n")] {
            edit("Circle.java", Some(&text));
            expect_left_out();
        }
        assert!([None, run].contains(&last_run()));
        // CLI generation and workspace adoption enforce the same limit.
        let changed = ["Circle.java".to_owned()];
        let mut generated = generate_for_command_line(&server, repository_id, &changed).generators;
        let kotlin = generated.remove(0);
        assert!(generated.is_empty());
        let unsupported = crate::mcp::types::WorkspacePreciseGenerationStatus::Unsupported;
        assert_eq!(kotlin.summary.status, unsupported);
        assert!(open().precise_left_out.is_some());
        expect_left_out();

        // The generation budget does not prohibit external coverage.
        let area = |line: usize, column: usize, roles: usize| json!({"symbol": "java area().", "range": [line, column, column + 4], "symbol_roles": roles});
        let other = json!({"documents": [
            {"relative_path": "Shape.java", "occurrences": [area(1, 8, 1)],
                "symbols": [{"symbol": "java area().", "display_name": "area", "kind": "method"}]},
            {"relative_path": "Circle.java", "occurrences": [area(3, use_of_area - 1, 0)]},
        ]});
        write(".frigg/scip/other.json", &other.to_string());
        assert_eq!(left_out(), None);
        let (_, answer) = navigation_answers(&server, &questions[0]).remove(0);
        assert_eq!(answer["mode"], "precise", "{answer}");
        assert_eq!(answer["matches"][0]["path"], "Shape.java");
        fs::remove_file(workspace_root.join(".frigg/scip/other.json"))
            .expect("failed to remove an index");
        expect_left_out();

        // Recompute the estimate after applying generation exclusions.
        let generate = || {
            server.maybe_spawn_workspace_precise_generation(&workspace, &[], &[]);
            last_run();
        };
        generate();
        assert!(!index.exists());
        let excludes = r#"{"precise": {"generation_excludes": ["Circle.java"]}}"#;
        write(".frigg/precise.json", excludes);
        generate();
        assert!(index.is_file());
        assert_eq!(left_out(), None);
        fs::remove_file(workspace_root.join(".frigg/precise.json"))
            .expect("failed to remove the config");

        // Without watcher events, recheck the budget even if the old index remains on disk.
        write("Circle.java", circle);
        assert_eq!(open().precise_left_out, None);
        expect_precise();
        write("Extra.java", "");
        assert_eq!(
            server.usable_scip_files(&workspace).artifact_digests.len(),
            1
        );
        expect_heuristic();
        assert!(index.is_file() && left_out().is_some());
        edit("Extra.java", None);
        last_run();
        expect_precise();

        // Recovery must also respect the memory budget.
        fs::remove_dir_all(workspace_root.join(".frigg/jvm")).expect("remove the index");
        edit("Circle.java", Some(&format!("{circle}\n")));
        last_run();
        expect_left_out();
    });

    LOWER_LIMITS
        .lock()
        .expect("no test should panic with the lock")
        .remove(&workspace_root);
    let _ = fs::remove_dir_all(workspace_root);
    let _ = fs::remove_dir_all(bin_dir);
}
