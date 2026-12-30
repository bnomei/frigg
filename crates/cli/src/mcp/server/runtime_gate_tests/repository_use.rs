//! Idle cache eviction while a session keeps a repository open and watched.

use super::*;

const KEPT_UNUSED: Duration = Duration::from_millis(300);

struct Session {
    root: PathBuf,
    server: FriggMcpServer,
    tasks: Arc<RwLock<RuntimeTaskRegistry>>,
    watch: Arc<crate::watch::WatchRuntime>,
    repository_id: String,
}

impl Session {
    fn start(name: &str) -> Self {
        let root = temp_workspace_root(name);
        let write = |path: &str, text: &str| fs::write(root.join(path), text);
        fs::create_dir_all(root.join("src")).expect("failed to create source directory");
        write("Cargo.toml", "[package]\nname = \"demo\"\n").expect("failed to write manifest");
        write("src/lib.rs", "pub fn first() {}\n").expect("failed to write source");

        let mut config = FriggConfig::from_workspace_roots(vec![root.clone()])
            .expect("workspace root must produce valid config");
        config.watch = WatchConfig {
            mode: WatchMode::On,
            debounce_ms: 25,
            retry_ms: 100,
            ..WatchConfig::default()
        };
        let tasks = Arc::new(RwLock::new(RuntimeTaskRegistry::new()));
        let manifests = Arc::new(RwLock::new(ValidatedManifestCandidateCache::default()));
        let server = FriggMcpServer::new_with_runtime(
            config.clone(),
            RuntimeProfile::StdioAttached,
            true,
            Arc::clone(&tasks),
            Arc::clone(&manifests),
        );
        let watch = maybe_start_watch_runtime(
            &config,
            RuntimeTransportKind::Stdio,
            Arc::clone(&tasks),
            manifests,
            Some(server.repository_cache_invalidation_callback()),
        )
        .expect("watch runtime should start")
        .map(Arc::new)
        .expect("watch runtime should be enabled");
        server.set_watch_runtime(Some(Arc::clone(&watch)));
        server.test_set_kept_unused(KEPT_UNUSED);
        let workspace = server.known_workspaces().remove(0);
        server
            .adopt_workspace(&workspace, true)
            .expect("session should adopt workspace");
        Self {
            root,
            server,
            tasks,
            watch,
            repository_id: workspace.repository_id,
        }
    }

    fn call(&self) -> FriggMcpServer {
        self.server.clone().recording_uses()
    }

    fn has_symbols(&self) -> bool {
        let cache = self.server.cache_state.symbol_corpus_cache.read();
        cache.expect("cache should not be poisoned").total_bytes() > 0
    }

    fn is_watching(&self) -> bool {
        self.watch.lease_status(&self.repository_id).active
    }

    fn running_tasks(&self) -> usize {
        let tasks = self.tasks.read().expect("tasks should not be poisoned");
        tasks.active_tasks().len()
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.server.set_watch_runtime(None);
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn symbols_of(call: &FriggMcpServer) -> Vec<String> {
    let corpora = call
        .collect_repository_symbol_corpora(None)
        .expect("symbols should be read");
    let symbols = corpora.iter().flat_map(|corpus| corpus.symbols.iter());
    symbols.map(|symbol| symbol.name.clone()).collect()
}

async fn wait_until(what: &str, mut is_so: impl FnMut() -> bool) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    while !is_so() {
        assert!(tokio::time::Instant::now() < deadline, "never: {what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn caches_stay_while_a_call_or_an_index_run_uses_the_repository() {
    let session = Session::start("caches-in-use");
    let call = session.call();
    assert_eq!(symbols_of(&call), ["first"]);
    // A blocking worker can outlive the client request.
    let search = call.clone();
    drop(call);
    tokio::time::sleep(3 * KEPT_UNUSED).await;
    assert!(session.has_symbols(), "a call is running");

    let mut index_run = RuntimeTaskGuard::start(
        Arc::clone(&session.tasks),
        RuntimeTaskKind::ChangedIndex,
        session.repository_id.clone(),
        "test",
        None,
    );
    drop(search);
    tokio::time::sleep(3 * KEPT_UNUSED).await;
    assert!(session.has_symbols(), "an index run is going");

    index_run.finish(RuntimeTaskStatus::Succeeded, None);
    wait_until("caches freed", || !session.has_symbols()).await;
}

#[test]
fn edits_reach_the_index_of_an_unused_repository_and_leave_its_caches_empty() {
    // Isolate the built-in resolver from other tests' fake rust-analyzer installations.
    let without_tools = temp_workspace_root("caches-of-unused-repository-bin");
    with_fake_precise_generator_path(&without_tools, || {
        let runtime = tokio::runtime::Runtime::new().expect("runtime should start");
        runtime.block_on(async {
            let session = Session::start("caches-of-unused-repository");
            let workspace = session.server.known_workspaces().remove(0);
            session
                .server
                .maybe_spawn_workspace_precise_generation(&workspace, &[], &[]);
            let own_index = session.root.join(".frigg/rust");
            wait_until("index of the resolver", || own_index.is_dir()).await;
            wait_until("quiet server", || session.running_tasks() == 0).await;
            assert_eq!(symbols_of(&session.call()), ["first"]);
            wait_until("caches freed", || !session.has_symbols()).await;
            assert!(
                session.is_watching(),
                "the session still has the repository"
            );

            let recent_generations = || {
                let tasks = session.tasks.read().expect("tasks should not be poisoned");
                let tasks = tasks.recent_tasks();
                let generations = tasks.iter().filter(|task| {
                    task.kind == RuntimeTaskKind::PreciseGenerate
                        && task.status == RuntimeTaskStatus::Succeeded
                });
                generations.count()
            };
            let before = recent_generations();
            fs::write(session.root.join("src/lib.rs"), "pub fn second() {}\n")
                .expect("failed to edit source");
            wait_until("resolver ran", || recent_generations() > before).await;
            wait_until("quiet server", || session.running_tasks() == 0).await;
            assert!(!session.has_symbols(), "nobody asked for them");

            assert_eq!(symbols_of(&session.call()), ["second"]);
            assert!(session.has_symbols());
            let has_graph = || {
                let cache = session.server.cache_state.precise_graph_cache.read();
                cache.expect("cache should not be poisoned").total_bytes() > 0
            };
            {
                let call = session.call();
                let corpora = call
                    .collect_repository_symbol_corpora(None)
                    .expect("symbols");
                call.precise_graph_for_corpus(&corpora[0], call.find_references_resource_budgets())
                    .expect("graph");
                assert!(has_graph());
            }
            wait_until("caches freed again", || {
                !session.has_symbols() && !has_graph()
            })
            .await;
            assert!(session.is_watching());
            // The watcher can recreate SQLite before a recursive deletion reaches its parent.
            let lost = tempfile::tempdir().expect("temporary directory for lost indexes");
            fs::rename(session.root.join(".frigg"), lost.path().join(".frigg"))
                .expect("move indexes out of the watched repository");
            fs::write(session.root.join("src/lib.rs"), "pub fn third() {}\n")
                .expect("edit after loss");
            wait_until("resolver restored without a call", || {
                own_index.join("index.sources").is_file()
            })
            .await;
            wait_until("quiet server", || session.running_tasks() == 0).await;
            assert!(
                !session.has_symbols() && !has_graph(),
                "recovery should not repopulate caches"
            );
            assert_eq!(symbols_of(&session.call()), ["third"]);
        });
    });
    let _ = fs::remove_dir_all(&without_tools);
}
