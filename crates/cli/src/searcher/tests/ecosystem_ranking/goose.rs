//! Regression tests for Goose hybrid ranking that finds `main.goose` among prose and scripts.

use super::*;

/// The layout of a small Goose command line program: a flat package next to guides and Python
/// scripts that repeat the words of the question more often than the source does.
const CLI_FILES: &[(&str, &str)] = &[
    (
        "main.goose",
        "import schema;\nimport rows;\n\nfn main() {\n    match args()[1] {\n        \"schema\" => schema::print_schema(),\n        \"rows\" => rows::print_rows(),\n        _ => usage(),\n    }\n}\n",
    ),
    (
        "schema.goose",
        "namespace schema;\n\n// Runs the schema command.\nfn print_schema() {}\n",
    ),
    (
        "rows.goose",
        "namespace rows;\n\n// Runs the rows command.\nfn print_rows() {}\n",
    ),
    (
        "README.md",
        "# peek\n\nStart the command line program and run commands: `peek schema`, `peek rows`.\n",
    ),
    (
        "GUIDE.md",
        "# Guide\n\nWhere to start: the command line program starts and dispatches commands.\n",
    ),
    (
        "BENCHMARKS.md",
        "# Benchmarks\n\nStart the program, then run the schema and rows commands from the command line.\n",
    ),
    (
        "tools/run_commands.py",
        "# start the program and dispatch commands from the command line\ndef start_program(commands):\n    dispatch(commands)\n",
    ),
    (
        "tests/schema_hostile.py",
        "# start the program and run schema commands\ndef test_start_program_commands():\n    pass\n",
    ),
];

#[test]
fn hybrid_ranking_goose_entrypoint_queries_find_main() -> FriggResult<()> {
    let root = temp_workspace_root("hybrid-goose-entrypoint");
    prepare_workspace(&root, CLI_FILES)?;
    let searcher = TextSearcher::new(FriggConfig::from_workspace_roots(vec![root.clone()])?);
    for (query, last_rank) in [
        ("peek cli entrypoint", 2),
        ("Where does peek start and run its commands?", 5),
    ] {
        let output = searcher.search_hybrid_with_filters_using_executor(
            SearchHybridQuery {
                query: query.to_owned(),
                limit: last_rank,
                weights: HybridChannelWeights::default(),
                semantic: Some(false),
            },
            SearchFilters::default(),
            &SemanticRuntimeCredentials::default(),
            &PanicSemanticQueryEmbeddingExecutor,
        )?;
        let paths = output
            .matches
            .iter()
            .map(|entry| entry.document.path.as_str())
            .collect::<Vec<_>>();
        assert!(
            paths.contains(&"main.goose"),
            "prose and scripts that repeat {query:?} should not push out main.goose: {paths:?}"
        );
    }
    cleanup_workspace(&root);
    Ok(())
}
