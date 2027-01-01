//! Live edits, removals, and branch switches: compare hybrid ranking and relations with reindexing.
use super::*;
use crate::indexer::{IndexMode, index_repository_with_runtime_config};
use crate::searcher::projection_service::{ChangedFiles, ProjectionStoreService};

const HANDLER: &str = "<?php\nnamespace App\\Handlers;\nclass OrderHandler\n{\n    public function handle(): void {}\n}\n";
const LISTENER: &str = "<?php\nnamespace App\\Listeners;\nuse App\\Handlers\\OrderHandler;\nclass OrderListener\n{\n    public function handlers(): array\n    {\n        return [[OrderHandler::class, 'handle']];\n    }\n}\n";
const FILES: &[(&str, &str)] = &[
    ("composer.json", "{\"name\": \"app/orders\"}\n"),
    (
        "docs/handlers.md",
        "# Handlers\nHow an order handler is called.\n",
    ),
    ("src/Handlers/OrderHandler.php", HANDLER),
    (
        "src/Handlers/RefundHandler.php",
        "<?php\nnamespace App\\Handlers;\nclass RefundHandler extends OrderHandler {}\n",
    ),
    ("src/Listeners/OrderListener.php", LISTENER),
    (
        "src/Listeners/RefundListener.php",
        "<?php\nnamespace App\\Listeners;\nclass RefundListener extends OrderListener {}\n",
    ),
    (
        "tests/Handlers/OrderHandlerTest.php",
        "<?php\nnamespace Tests\\Handlers;\nuse App\\Handlers\\OrderHandler;\nclass OrderHandlerTest\n{\n    public function testHandle(): void { new OrderHandler(); }\n}\n",
    ),
    (
        "tests/Listeners/OrderListenerTest.php",
        "<?php\nnamespace Tests\\Listeners;\nuse App\\Listeners\\OrderListener;\nclass OrderListenerTest\n{\n    public function testHandlers(): void { new OrderListener(); }\n}\n",
    ),
];
const QUESTIONS: &[&str] = &[
    "OrderHandler",
    "where is an order handled",
    "tests for the order handler",
    "tests for each handler method",
    "command line entry point of the application",
];

pub(super) fn index(root: &Path, mode: IndexMode) -> FriggResult<()> {
    let db_path = ensure_provenance_db_parent_dir(root)?;
    Storage::new(&db_path).initialize()?;
    index_repository_with_runtime_config(
        "repo-001",
        root,
        &db_path,
        mode,
        &SemanticRuntimeConfig::default(),
        &SemanticRuntimeCredentials::default(),
    )?;
    Ok(())
}

/// Include scores so a ranking change cannot hide behind identical paths.
fn answers(searcher: &TextSearcher) -> FriggResult<Vec<String>> {
    let mut rows = Vec::new();
    for question in QUESTIONS {
        let output = searcher.search_hybrid(SearchHybridQuery {
            query: (*question).to_owned(),
            limit: 10,
            weights: HybridChannelWeights::default(),
            semantic: Some(false),
        })?;
        rows.extend(output.matches.iter().map(|row| {
            format!(
                "{question}: {}:{} {} {} {} {} {}",
                row.document.path,
                row.document.line,
                row.blended_score,
                row.lexical_score,
                row.witness_score,
                row.graph_score,
                row.excerpt
            )
        }));
    }
    Ok(rows)
}

#[test]
fn hybrid_search_answers_like_the_finished_index_before_changes_are_indexed() -> FriggResult<()> {
    type Change = fn(&Path) -> FriggResult<()>;
    let changes: &[(&str, Change)] = &[
        ("same content, new date", |root| {
            rewrite_file_with_new_mtime(&root.join("src/Handlers/OrderHandler.php"), HANDLER)
        }),
        ("edited", |root| {
            let edited =
                format!("{HANDLER}\nfunction order_handler_options(): array {{ return []; }}\n");
            fs::write(root.join("src/Handlers/OrderHandler.php"), edited).map_err(FriggError::Io)
        }),
        ("added", |root| {
            let added = "<?php\nnamespace App\\Handlers;\nclass OrderHandlerOptions {}\n";
            fs::write(root.join("src/Handlers/OrderHandlerOptions.php"), added)
                .and_then(|()| {
                    fs::write(
                        root.join("tests/Handlers/OrderHandlerOptionsTest.php"),
                        "<?php\nclass OrderHandlerOptionsTest {}\n",
                    )
                })
                .map_err(FriggError::Io)
        }),
        #[cfg(unix)]
        ("edited, next to a new file that cannot be read", |root| {
            use std::os::unix::fs::PermissionsExt;
            let unreadable = root.join("tests/Handlers/OrderHandlerOptionsTest.php");
            let edited = format!("{HANDLER}\nfunction order_handler_options() {{}}\n");
            fs::write(root.join("src/Handlers/OrderHandler.php"), edited)
                .and_then(|()| fs::write(&unreadable, "<?php\nclass OrderHandlerOptionsTest {}\n"))
                .and_then(|()| fs::set_permissions(&unreadable, fs::Permissions::from_mode(0o000)))
                .map_err(FriggError::Io)
        }),
        ("deleted", |root| {
            fs::remove_file(root.join("tests/Listeners/OrderListenerTest.php"))
                .map_err(FriggError::Io)
        }),
        ("renamed, so there are as many files as before", |root| {
            fs::rename(
                root.join("src/Handlers/RefundHandler.php"),
                root.join("src/Handlers/BigOrderHandler.php"),
            )
            .map_err(FriggError::Io)
        }),
        (
            "edited, next to an edit that keeps size and date and that no index run sees",
            |root| {
                let notes = root.join("docs/handlers.md");
                let written_at = fs::metadata(&notes).and_then(|notes| notes.modified());
                fs::write(&notes, "# Handlers\nHow an order listener is asked.\n")
                    .and_then(|()| fs::File::options().write(true).open(&notes))
                    .and_then(|notes| notes.set_modified(written_at?))
                    .map_err(FriggError::Io)?;
                let edited = LISTENER.replace("handlers()", "listOfHandlers()");
                fs::write(root.join("src/Listeners/OrderListener.php"), edited)
                    .map_err(FriggError::Io)
            },
        ),
        (
            "edited, indexed, and edited back to what the searcher saw last",
            |root| {
                let listener = root.join("src/Listeners/OrderListener.php");
                let edited = format!("{LISTENER}\nclass OrderHandler {{}}\n");
                fs::write(&listener, edited).map_err(FriggError::Io)?;
                index(root, IndexMode::ChangedOnly)?;
                fs::write(&listener, LISTENER).map_err(FriggError::Io)
            },
        ),
        (
            "edited, and an index run stopped before it stored rows",
            |root| {
                let edited = format!(
                    "{HANDLER}\nfunction order_handler_options(): array {{ return []; }}\n"
                );
                fs::write(root.join("src/Handlers/OrderHandler.php"), edited)
                    .map_err(FriggError::Io)?;
                let paths = FILES.iter().map(|(path, _)| *path).collect::<Vec<_>>();
                seed_manifest_snapshot(root, "repo-001", "snapshot-without-rows", &paths)
            },
        ),
    ];
    for (name, change) in changes {
        let root = temp_workspace_root("changed-files-answers");
        prepare_workspace(&root, FILES)?;
        index(&root, IndexMode::Full)?;
        let config = FriggConfig::from_workspace_roots(vec![root.clone()])?;
        // Warm the cache before editing the workspace.
        let searcher = TextSearcher::new(config.clone());
        answers(&searcher)?;
        change(&root)?;
        let before_indexing = answers(&searcher)?;
        index(&root, IndexMode::ChangedOnly)?;
        let indexed = answers(&TextSearcher::new(config))?;
        assert_eq!(before_indexing, indexed, "{name}");
        cleanup_workspace(&root);
    }
    Ok(())
}

#[test]
fn new_and_removed_files_relate_the_others_like_the_finished_index() -> FriggResult<()> {
    let root = temp_workspace_root("changed-files-relations");
    // Enough tests that their relations fill several stored blocks.
    let parts = (100..400).flat_map(|part| {
        let folder = part / 10;
        [
            format!("src/area{folder}/part{part}.rs"),
            format!("tests/area{folder}/part{part}_test.rs"),
        ]
    });
    let parts = parts.collect::<Vec<_>>();
    let files = parts.iter().map(|path| (path.as_str(), "// Part\n"));
    let order = "<?php\nclass Order { function cart() { return Cart::class; } }\n";
    let linked = [
        ("lib/Cart.php", "<?php\nclass Cart {}\n"),
        ("lib/Order.php", order),
        ("packages/shop/src/main.rs", "fn main() {}\n"),
        ("packages/shop/src/package.json", "{}\n"),
    ];
    prepare_workspace(&root, &files.chain(linked).collect::<Vec<_>>())?;
    index(&root, IndexMode::Full)?;
    let config = FriggConfig::from_workspace_roots(vec![root.clone()])?;
    let searcher = TextSearcher::new(config.clone());

    let remove = |path: &str| fs::remove_file(root.join(path)).map_err(FriggError::Io);
    let write = |path: &str| {
        let file = root.join(path);
        fs::create_dir_all(file.parent().expect("folder of the file"))
            .and_then(|()| fs::write(file, "// Part\n"))
            .map_err(FriggError::Io)
    };
    let before = relations(&searcher)?;
    remove("lib/Cart.php")?;
    for number in [100, 217, 399] {
        remove(&format!("src/area{}/part{number}.rs", number / 10))?;
    }
    remove("tests/area25/part255_test.rs")?;
    write("a/first_test.rs")?;
    write("packages/shop/src/cart.rs")?;
    write("src/area30/part305_other.rs")?;
    write("tests/area99/part255_test.rs")?;
    write("zoo/part399_test.rs")?;

    let before_indexing = relations(&searcher)?;
    index(&root, IndexMode::ChangedOnly)?;
    let indexed = relations(&TextSearcher::new(config))?;
    assert_ne!(before, indexed);
    assert_eq!(before_indexing, indexed);
    cleanup_workspace(&root);
    Ok(())
}

#[test]
fn the_first_relations_of_a_repository_are_those_of_the_finished_index() -> FriggResult<()> {
    let root = temp_workspace_root("changed-files-first-relations");
    prepare_workspace(&root, &[("notes.md", "# Notes\n")])?;
    index(&root, IndexMode::Full)?;
    let config = FriggConfig::from_workspace_roots(vec![root.clone()])?;
    let searcher = TextSearcher::new(config.clone());
    let before = relations(&searcher)?;
    prepare_workspace(
        &root,
        &[
            ("src/cart.rs", "pub fn cart() {}\n"),
            ("tests/cart_test.rs", "fn test_cart() {}\n"),
        ],
    )?;
    let before_indexing = relations(&searcher)?;
    index(&root, IndexMode::ChangedOnly)?;
    let indexed = relations(&TextSearcher::new(config))?;
    assert_ne!(before, indexed);
    assert_eq!(before_indexing, indexed);
    cleanup_workspace(&root);
    Ok(())
}

/// Preserve relation order as seen by the ranker.
fn relations(searcher: &TextSearcher) -> FriggResult<Vec<String>> {
    let every_file = SearchTextQuery {
        query: String::new(),
        path_regex: None,
        limit: 1,
    };
    let filters = normalize_search_filters(SearchFilters::default())?;
    let universe = searcher.build_candidate_universe_with_attribution(&every_file, &filters);
    let repository = &universe.universe.repositories[0];
    let service = &searcher.projection_store_service;
    let context = service
        .load_projected_graph_context_for_repository(repository)
        .expect("the repository is indexed");
    let snapshot_id = repository.snapshot_id.as_deref();
    let coverage = snapshot_id.and_then(|id| service.subtree_coverage(repository, id));
    let coverage = coverage.expect("the repository is indexed");
    let blocks = context.relations.iter();
    let rows = blocks.flat_map(|block| {
        block.iter().map(|relation| {
            let ends = [block.path(relation.src), block.path(relation.dst)];
            format!(
                "{ends:?} {} {}",
                block.name(relation.kind),
                relation.score_hint
            )
        })
    });
    Ok(rows
        .chain(coverage.iter().map(|row| format!("{row:?}")))
        .collect())
}

#[test]
fn embeddings_answer_for_the_text_that_an_edit_left_in_place() -> FriggResult<()> {
    const PASSAGE: &str = "fn again() {}\n";
    let root = temp_workspace_root("changed-files-embeddings");
    // The embedding for `moved.rs` belongs to the second occurrence.
    let twice = format!("{PASSAGE}\n\n\n{PASSAGE}");
    let files = [
        ("src/deleted.rs", PASSAGE, 1),
        ("src/edited.rs", PASSAGE, 1),
        ("src/moved.rs", twice.as_str(), 5),
        ("src/same.rs", PASSAGE, 1),
    ];
    prepare_workspace(&root, &files.map(|(path, text, _)| (path, text)))?;
    index(&root, IndexMode::Full)?;
    let storage = Storage::new(resolve_provenance_db_path(&root)?);
    let snapshot_id = storage
        .load_latest_manifest_snapshot_id("repo-001")?
        .expect("the index run stored a snapshot");
    let records = files.map(|(path, _, line)| SemanticChunkEmbeddingRecord {
        content_text: PASSAGE.to_owned(),
        start_line: line,
        end_line: line + 1,
        ..semantic_record("repo-001", &snapshot_id, path, 0, vec![1.0, 0.0])
    });
    storage.replace_semantic_embeddings_for_repository(
        "repo-001",
        &snapshot_id,
        "openai",
        "text-embedding-3-small",
        &records,
    )?;

    let mut config = FriggConfig::from_workspace_roots(vec![root.clone()])?;
    config.semantic_runtime = semantic_runtime_enabled(false);
    let ask = || -> FriggResult<Vec<(String, usize, usize)>> {
        let output = TextSearcher::new(config.clone()).search_hybrid_with_filters_using_executor(
            SearchHybridQuery {
                query: "how failures are handled".to_owned(),
                limit: 10,
                weights: HybridChannelWeights::default(),
                semantic: Some(true),
            },
            SearchFilters::default(),
            &SemanticRuntimeCredentials {
                openai_api_key: Some("test-openai-key".to_owned()),
                ..SemanticRuntimeCredentials::default()
            },
            &MockSemanticQueryEmbeddingExecutor::success(vec![1.0, 0.0]),
        )?;
        assert_eq!(output.note.semantic_status, HybridSemanticStatus::Ok);
        let mut found = output
            .matches
            .into_iter()
            .filter(|row| row.semantic_score > 0.0)
            .map(|row| {
                let anchor = row.anchor;
                (row.document.path, anchor.start_line, anchor.end_line)
            })
            .collect::<Vec<_>>();
        found.sort();
        Ok(found)
    };
    let found = |rows: &[(&str, usize, usize)]| {
        rows.iter()
            .map(|(path, start, end)| ((*path).to_owned(), *start, *end))
            .collect::<Vec<_>>()
    };
    let everything = found(&[
        ("src/deleted.rs", 1, 2),
        ("src/edited.rs", 1, 2),
        ("src/moved.rs", 5, 6),
        ("src/same.rs", 1, 2),
    ]);
    assert_eq!(ask()?, everything);

    fs::remove_file(root.join("src/deleted.rs"))
        .and_then(|()| fs::write(root.join("src/edited.rs"), "fn other() {}\n"))
        .and_then(|()| fs::write(root.join("src/moved.rs"), format!("// New\n{twice}")))
        .map_err(FriggError::Io)?;
    assert_eq!(
        ask()?,
        found(&[("src/moved.rs", 6, 7), ("src/same.rs", 1, 2)])
    );

    cleanup_workspace(&root);
    Ok(())
}

#[test]
fn hybrid_search_reads_changed_files_once_per_change() -> FriggResult<()> {
    let root = temp_workspace_root("changed-files-shared");
    prepare_workspace(&root, FILES)?;
    index(&root, IndexMode::Full)?;
    let service = ProjectionStoreService::new();
    // Only the projection store survives across requests.
    let ask = || -> FriggResult<(Arc<ChangedFiles>, String)> {
        let searcher = TextSearcher::with_runtime_projection_store_service(
            FriggConfig::from_workspace_roots(vec![root.clone()])?,
            Arc::new(RwLock::new(ValidatedManifestCandidateCache::default())),
            service.clone(),
        );
        let repository = searcher
            .first_repository_candidate_universe()
            .expect("the repository is listed");
        let anchors = service
            .load_projected_graph_context_for_repository(&repository)
            .expect("the index has rows")
            .anchors_by_path;
        let excerpts = anchors
            .get("src/Handlers/OrderHandler.php")
            .into_iter()
            .flatten()
            .map(|anchor| anchor.excerpt())
            .collect::<Vec<_>>()
            .join("\n");
        Ok((repository.changed_files, excerpts))
    };
    // Equal sizes and mtimes force content-based invalidation.
    let edited_at = SystemTime::now() + Duration::from_secs(60);
    let edit = |name: &str| {
        let path = root.join("src/Handlers/OrderHandler.php");
        fs::write(&path, format!("<?php\nclass {name} {{}}\n"))
            .and_then(|()| {
                fs::File::options()
                    .write(true)
                    .open(&path)?
                    .set_modified(edited_at)
            })
            .map_err(FriggError::Io)
    };

    edit("FirstName")?;
    let (first, excerpts) = ask()?;
    assert!(excerpts.contains("FirstName"), "{excerpts}");
    let (again, _) = ask()?;
    assert!(Arc::ptr_eq(&first, &again), "nothing changed in between");

    edit("OtherName")?;
    let (second, excerpts) = ask()?;
    assert!(excerpts.contains("OtherName"), "{excerpts}");
    assert!(!Arc::ptr_eq(&first, &second));

    index(&root, IndexMode::ChangedOnly)?;
    let (_, excerpts) = ask()?;
    assert!(excerpts.contains("OtherName"), "{excerpts}");
    assert!(
        !service.has_changed_files("repo-001"),
        "after indexing, questions use the validated snapshot again"
    );

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let path = root.join("src/Handlers/OrderHandler.php");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).map_err(FriggError::Io)?;
        if fs::read(&path).is_err() {
            let (changed, excerpts) = ask()?;
            assert!(changed.contains("src/Handlers/OrderHandler.php"));
            assert!(!excerpts.contains("OtherName"), "{excerpts}");
        }
    }

    cleanup_workspace(&root);
    Ok(())
}

#[test]
fn a_file_edited_after_switching_back_defines_the_name_in_its_live_text() -> FriggResult<()> {
    let root = temp_workspace_root("changed-files-kept-symbols");
    let paths = (0..crate::indexer::MANY_CHANGED_FILES)
        .map(|i| format!("src/file{i}.rs"))
        .collect::<Vec<_>>();
    let switch = |source| {
        let files = paths.iter().map(|path| (path.as_str(), source));
        prepare_workspace(&root, &files.collect::<Vec<_>>())
    };
    switch("fn before() {}\n")?;
    index(&root, IndexMode::Full)?;
    switch("fn middle() {}\n")?;
    index(&root, IndexMode::ChangedOnly)?;
    switch("fn before() {}\n")?;
    let searcher = TextSearcher::new(FriggConfig::from_workspace_roots(vec![root.clone()])?);
    let changed = searcher
        .first_repository_candidate_universe()
        .expect("the repository is listed")
        .changed_files;

    // Simulate a same-size, same-mtime edit between change detection and lazy loading.
    let edited = root.join(&paths[0]);
    let modified = fs::metadata(&edited)?.modified()?;
    fs::write(&edited, "fn edited() {}\n")?;
    fs::File::options()
        .write(true)
        .open(edited)?
        .set_modified(modified)?;
    let all = paths.iter().map(String::as_str).collect();
    assert_eq!(
        changed.files_that_define("edited", &all),
        [paths[0].as_str()]
    );
    let before = changed.files_that_define("before", &all);
    assert_eq!(before.len(), paths.len() - 1);
    assert!(!before.contains(&paths[0].as_str()));
    assert!(changed.files_that_define("middle", &all).is_empty());
    cleanup_workspace(&root);
    Ok(())
}

#[test]
fn reading_one_file_gives_the_rows_that_an_index_run_stores() -> FriggResult<()> {
    use crate::searcher::retrieval_projection::{
        file_may_have_terms, read_file_rows, scip_anchors_by_path, words_in_any_case,
    };

    let root = temp_workspace_root("changed-files-one-file");
    // Exceed both limits so live and indexed reads must agree on which terms and anchors survive.
    let many_symbols = (0..40)
        .map(|n| format!("pub fn order_step_{n}() {{}}\npub struct OrderStep{n};\n"))
        .collect::<String>();
    let mut files = FILES.to_vec();
    files.extend([
        ("src/main.rs", "mod steps;\nfn main() { steps::order_step_1(); }\n"),
        ("src/steps.rs", many_symbols.as_str()),
        (
            "src/shapes.rs",
            "pub trait Shape { const SIDES: usize; }\npub struct Square { size: u8 }\nimpl Shape for Square { const SIDES: usize = 4; }\npub enum Corner { Left }\npub type Edge = u8;\n",
        ),
        (
            "cart/line.blood",
            "module cart.line\nstruct Line { amount: Int }\nfn total(line: Line) -> Int { line.amount }\n",
        ),
        (
            "shop/cart.goose",
            "namespace cart;\nstruct Line { price: i64, count: i64 }\nenum Status { Open, Paid { by: i64 } }\nfn total(line: Line&) -> i64 { line.price * line.count }\n",
        ),
        (
            "tests/Support/OrderFactory.php",
            "<?php\nnamespace Tests\\Support;\ninterface MakesOrders {}\nenum Size { case Small; }\nclass OrderFactory { public int $count; public function make(): void {} }\n",
        ),
        (".github/workflows/release.yml", "name: release\njobs:\n  build:\n"),
        (
            "resources/views/orders.blade.php",
            "<x-layout>\n@include('orders.list')\n</x-layout>\n",
        ),
        // The prefilter must recognize Blade view names even when they occur only in the path.
        ("resources/views/vendor/_row.blade.php", "<td></td>\n"),
        ("notes/empty.txt", ""),
        (
            ".frigg/scip/fixture.json",
            r#"{"documents": [{
                "relative_path": "src/steps.rs",
                "occurrences": [
                    {"symbol": "pkg steps/order_step_7().", "range": [14, 7, 19], "symbol_roles": 1},
                    {"symbol": "pkg steps/OrderStep7#", "range": [15, 11, 21], "symbol_roles": 1}
                ],
                "symbols": [
                    {"symbol": "pkg steps/order_step_7().", "display_name": "order_step_7", "kind": "function"},
                    {"symbol": "pkg steps/OrderStep7#", "display_name": "OrderStep7", "kind": "struct"}
                ]
            }]}"#,
        ),
    ]);
    prepare_workspace(&root, &files)?;
    fs::write(
        root.join("notes/latin1.php"),
        b"<?php // caf\xe9\nclass Caf {}\n",
    )
    .map_err(FriggError::Io)?;
    let paths = files
        .iter()
        .map(|(path, _)| (*path).to_owned())
        .chain(["notes/latin1.php".to_owned()])
        .filter(|path| !path.starts_with(".frigg/"))
        .collect::<Vec<_>>();

    let stored = projections_of_all_files(&root, &paths)?;
    let scip_anchors = scip_anchors_by_path("repo-001", &root, paths.iter().map(String::as_str));
    assert!(
        stored
            .path_anchor_sketches
            .iter()
            .any(|row| row.anchor_kind == "scip_definition")
    );
    for path in &paths {
        let of_scip = scip_anchors.get(path).map_or(&[][..], Vec::as_slice);
        let read = read_file_rows(&root, path, of_scip, None);
        let terms = stored
            .path_surface_terms
            .iter()
            .find(|row| row.path == *path);
        assert_eq!(Some(&read.surface_terms), terms, "{path}");
        let may_have = |word: &str| {
            let pattern = words_in_any_case(&[word]).expect("the pattern should compile");
            file_may_have_terms(&root, path, &[word], &pattern)
        };
        for term in read.surface_terms.term_weights.keys() {
            assert!(may_have(term), "{path} has the term {term}");
        }
        for term in &read.surface_terms.exact_terms {
            assert!(may_have(term), "{path} has the term {term}");
        }
        assert!(!may_have("absent"), "{path} would be parsed for any word");
        let anchors = stored
            .path_anchor_sketches
            .iter()
            .filter(|row| row.path == *path);
        assert!(
            read.anchors.iter().eq(anchors),
            "{path}: {:?}",
            read.anchors
        );
    }

    cleanup_workspace(&root);
    Ok(())
}
