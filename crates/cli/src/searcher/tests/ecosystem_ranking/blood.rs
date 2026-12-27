//! Regression tests for Blood hybrid ranking that finds `main.blood` and `*_tests.blood` among prose and scripts.

use super::*;
use crate::searcher::policy::PostSelectionTrace;

/// The layout of a small Blood command line program: a flat package next to guides and Python
/// scripts that repeat the words of the question more often than the source does.
const CLI_FILES: &[(&str, &str)] = &[
    (
        "main.blood",
        "namespace fcb\n\nfn main(args: Vec<str>) -> i32 {\n    match args[1] {\n        \"scrape\" => scrape(args)\n        \"crawl\" => crawl(args)\n        _ => usage()\n    }\n}\n",
    ),
    (
        "crawl.blood",
        "namespace fcb\n\n/// Runs the crawl command.\npub fn crawl(args: Vec<str>) -> i32 { 0 }\n",
    ),
    (
        "scrape.blood",
        "namespace fcb\n\n/// Runs the scrape command.\npub fn scrape(args: Vec<str>) -> i32 { 0 }\n",
    ),
    (
        "charset.blood",
        "namespace fcb\n\n/// Decodes the charset of a page.\npub fn decode_charset(bytes: Vec<u8>) -> str { \"\" }\n",
    ),
    (
        "charset_tests.blood",
        "namespace fcb\n\ntest \"windows-1252 page\" { assert decode_charset([]) == \"\" }\n",
    ),
    (
        "package.blood",
        "Package {\n    name: \"fcb\"\n    version: \"0.1.0\"\n    src: \".\"\n    entry: \"fcb.main\"\n}\n",
    ),
    (
        "README.md",
        "# fcb\n\nStart the command line program and run commands: `fcb scrape`, `fcb crawl`. Tests cover the charset and the package.\n",
    ),
    (
        "GUIDE.md",
        "# Guide\n\nWhere to start: the command line program starts and dispatches commands. Which charset a page declares, which tests cover it, which package version.\n",
    ),
    (
        "BENCHMARKS.md",
        "# Benchmarks\n\nStart the program, then run the scrape and crawl commands from the command line. Charset and package tests are excluded.\n",
    ),
    (
        "tools/run_commands.py",
        "# start the program and dispatch commands from the command line\ndef start_program(commands):\n    dispatch(commands)\n",
    ),
    (
        "tests/crawl_hostile.py",
        "# start the program and run crawl commands; charset tests for the package\ndef test_start_program_commands():\n    pass\n",
    ),
];

fn ranked(root_name: &str, query: &str) -> FriggResult<(Vec<String>, PostSelectionTrace)> {
    let root = temp_workspace_root(root_name);
    prepare_workspace(&root, CLI_FILES)?;
    let searcher = TextSearcher::new(FriggConfig::from_workspace_roots(vec![root.clone()])?);
    let output = searcher.search_hybrid_with_filters_using_executor_with_trace(
        SearchHybridQuery {
            query: query.to_owned(),
            limit: 5,
            weights: HybridChannelWeights::default(),
            semantic: Some(false),
        },
        SearchFilters::default(),
        &SemanticRuntimeCredentials::default(),
        &PanicSemanticQueryEmbeddingExecutor,
    )?;
    cleanup_workspace(&root);
    let paths = output
        .matches
        .iter()
        .map(|entry| entry.document.path.clone())
        .collect();
    let trace = output
        .post_selection_trace
        .expect("trace capture should be enabled");
    Ok((paths, trace))
}

#[test]
fn hybrid_ranking_blood_entrypoint_queries_find_main() -> FriggResult<()> {
    for (query, last_rank) in [
        ("fcb cli entrypoint", 2),
        ("Where does fcb start and run its commands?", 5),
    ] {
        let (paths, trace) = ranked("hybrid-blood-entrypoint", query)?;
        assert!(
            paths
                .iter()
                .take(last_rank)
                .any(|path| path == "main.blood"),
            "prose and scripts that repeat {query:?} should not push out main.blood: {paths:?} trace={trace:?}"
        );
    }
    Ok(())
}

#[test]
fn hybrid_ranking_blood_test_queries_count_tests_files_as_tests() -> FriggResult<()> {
    let (paths, trace) = ranked(
        "hybrid-blood-tests",
        "Which files decode the charset, and which tests cover it?",
    )?;
    assert_eq!(paths[..2], ["charset.blood", "charset_tests.blood"]);
    // When `charset_tests.blood` is not known to be a test, `post_selection.runtime_companion_tests`
    // looks for one and puts the unrelated Python test in place of a selected file.
    assert!(
        trace.events.is_empty() && !paths.contains(&"tests/crawl_hostile.py".to_owned()),
        "the selected Blood test should satisfy the companion-test rule: {paths:?} trace={trace:?}"
    );
    Ok(())
}
