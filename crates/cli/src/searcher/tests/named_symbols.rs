//! Questions that contain a name from code.

use super::changed_files::index;
use super::*;
use crate::indexer::IndexMode;

/// The paths of an answer, best first.
fn answer(searcher: &TextSearcher, query: &str, limit: usize) -> FriggResult<Vec<String>> {
    Ok(answer_and_gap(searcher, query, limit)?.0)
}

/// The paths of an answer, best first, and whether it says that files are left out.
fn answer_and_gap(
    searcher: &TextSearcher,
    query: &str,
    limit: usize,
) -> FriggResult<(Vec<String>, bool)> {
    let output = searcher.search_hybrid(SearchHybridQuery {
        query: query.to_owned(),
        limit,
        weights: HybridChannelWeights::default(),
        semantic: Some(false),
    })?;
    let paths = output.matches.into_iter().map(|row| row.document.path);
    Ok((paths.collect(), output.omits_files))
}

/// The notes contain every other word of the questions more often than the search looks for.
#[test]
fn hybrid_search_puts_files_with_a_named_symbol_first() -> FriggResult<()> {
    let notes = "where does it work and what does it cover\n".repeat(300);
    let chart = "fn draw(sum: ByteMultiple) -> ByteMultiple { ByteMultiple::of(sum) }\n".repeat(9);
    let show = "fn show(hex: HexView, tree: TreeView) {}\n".repeat(9);
    let root = temp_workspace_root("hybrid-named-symbols");
    prepare_workspace(
        &root,
        &[
            ("a/notes.md", &notes),
            ("b/notes.md", &notes),
            ("src/chart.rs", &chart),
            ("src/show.rs", &show),
            ("src/old_units.rs", "pub enum ByteMultiple { Kilo }\n"),
            (
                "src/units.rs",
                "pub enum ByteMultiple { Kilo }\npub struct SmallUnit;\n",
            ),
            (
                "src/common.rs",
                &"pub struct AllUnits(Box<AllUnits>);\n".repeat(100),
            ),
            (
                "src/start.rs",
                "// HexView starts here.\npub fn start() {}\n",
            ),
        ],
    )?;
    index(&root, IndexMode::Full)?;
    let searcher = TextSearcher::new(FriggConfig::from_workspace_roots(vec![root.clone()])?);

    for limit in [1, 2, 5, 200] {
        let files = answer(&searcher, "How does ByteMultiple work?", limit)?;
        let definition = files[0].as_str();
        assert!(
            ["src/old_units.rs", "src/units.rs"].contains(&definition),
            "limit {limit}: {files:?}"
        );
        // A second definition does not push down a file that ranks higher.
        if limit > 1 {
            assert_eq!(files[1], "src/chart.rs", "limit {limit}: {files:?}");
        }
    }
    let files = answer(&searcher, "Does ByteMultiple cover what SmallUnit does?", 5)?;
    assert_eq!(files[..2], ["src/units.rs", "src/chart.rs"], "{files:?}");
    assert!(files.contains(&"a/notes.md".to_owned()), "{files:?}");

    // A name that no file defines counts too.
    let files = answer(&searcher, "Where does HexView work?", 5)?;
    assert_eq!(files[..2], ["src/show.rs", "src/start.rs"], "{files:?}");
    // A name with too many matches does not.
    let files = answer(&searcher, "Where does AllUnits work?", 5)?;
    assert_eq!(files[0], "a/notes.md", "{files:?}");

    // Definitions in new and edited files count before the next index run, and removed ones do not.
    let write = |path: &str, text: &str| fs::write(root.join(path), text).map_err(FriggError::Io);
    let first_files = || {
        let searcher = TextSearcher::new(FriggConfig::from_workspace_roots(vec![root.clone()])?);
        let first = |name: &str| {
            let files = answer(&searcher, &format!("Where does {name} work?"), 5)?;
            Ok::<_, FriggError>(files[0].clone())
        };
        Ok::<_, FriggError>([first("HexView")?, first("TreeView")?])
    };
    write("src/start.rs", "pub struct HexView;\n")?;
    write("src/tree.rs", "pub struct TreeView;\n")?;
    assert_eq!(first_files()?, ["src/start.rs", "src/tree.rs"]);
    index(&root, IndexMode::ChangedOnly)?;
    assert_eq!(first_files()?, ["src/start.rs", "src/tree.rs"]);
    write("src/start.rs", "// HexView was here.\n")?;
    assert_eq!(first_files()?, ["src/show.rs", "src/tree.rs"]);

    cleanup_workspace(&root);
    Ok(())
}

/// `many.rs` has more matches than the ranking looks at, and a question about tests also finds
/// tests that lack the name.
#[test]
fn hybrid_search_lists_every_file_with_a_name_before_the_others() -> FriggResult<()> {
    let many = "fn draw(sum: ByteMultiple) -> ByteMultiple { sum } // maxTableSize\n".repeat(40);
    let root = temp_workspace_root("hybrid-named-symbols-first");
    prepare_workspace(
        &root,
        &[
            ("src/many.rs", &many),
            (
                "src/table.rs",
                "// Shows a ByteMultiple up to maxTableSize.\n",
            ),
            ("src/units.rs", "pub enum ByteMultiple { Kilo }\n"),
            ("src/zebra.rs", "// Prints a ByteMultiple.\n"),
            (
                "tests/size_test.rs",
                "#[test]\nfn size() { ByteMultiple::Kilo; }\n",
            ),
            ("tests/start_test.rs", "#[test]\nfn start() {}\n"),
            (
                "tests/tests_cover_all_test.rs",
                "#[test]\nfn tests_cover() {}\n",
            ),
        ],
    )?;
    index(&root, IndexMode::Full)?;
    let searcher = TextSearcher::new(FriggConfig::from_workspace_roots(vec![root.clone()])?);

    let expected = [
        "src/units.rs",
        "src/many.rs",
        "tests/size_test.rs",
        "src/table.rs",
        "src/zebra.rs",
        "tests/tests_cover_all_test.rs",
        "tests/start_test.rs",
    ];
    for limit in [2, 5, 7] {
        let files = answer(&searcher, "Which tests cover ByteMultiple?", limit)?;
        assert_eq!(files, expected[..limit], "limit {limit}");
    }
    // The same holds for a name that no file defines.
    let files = answer(&searcher, "Which tests cover maxTableSize?", 3)?;
    let expected = [
        "src/many.rs",
        "src/table.rs",
        "tests/tests_cover_all_test.rs",
    ];
    assert_eq!(files, expected);

    cleanup_workspace(&root);
    Ok(())
}

/// One file has the name often, and the notes have every other word of the questions. Only with
/// 200 rows does the text search read all files.
#[test]
fn hybrid_search_ignores_an_undefined_name_that_many_files_have() -> FriggResult<()> {
    let notes = "where does it work and what does it cover\n".repeat(300);
    let root = temp_workspace_root("hybrid-common-names");
    let mut files = vec![("a/notes.md".to_owned(), notes)];
    for number in 1..=7 {
        let mut text = "// Reads maxTableSize for a ByteMultiple.\n".repeat(8);
        if number < 7 {
            text.push_str("// Reads minTableSize.\n");
        }
        files.push((format!("src/part{number}.rs"), text));
    }
    let units = "pub enum ByteMultiple { Kilo }\n";
    files.push(("src/units.rs".to_owned(), units.to_owned()));
    let files = files.iter().map(|(path, text)| (path.as_str(), &**text));
    prepare_workspace(&root, &files.collect::<Vec<_>>())?;
    index(&root, IndexMode::Full)?;
    let searcher = TextSearcher::new(FriggConfig::from_workspace_roots(vec![root.clone()])?);

    for (name, limit, counts, omits_files) in [
        ("minTableSize", 1, false, true),
        ("minTableSize", 2, true, true),
        ("maxTableSize", 2, false, true),
        ("maxTableSize", 3, true, true),
        ("maxTableSize", 200, true, false),
        // A name with a definition always counts.
        ("ByteMultiple", 1, true, true),
    ] {
        let question = format!("Where does {name} work?");
        let (files, says_so) = answer_and_gap(&searcher, &question, limit)?;
        let is_first = files[0].starts_with("src/");
        assert_eq!(is_first, counts, "{name}, limit {limit}: {files:?}");
        assert_eq!(says_so, omits_files, "{name}, limit {limit}: {files:?}");
    }
    // The text search takes twelve words, and here the name comes after them.
    let question = "Please explain slowly which former colleague first wrote down some helpful \
                    remarks regarding minTableSize";
    assert_eq!(answer_and_gap(&searcher, question, 1)?, (vec![], true));
    assert_eq!(answer_and_gap(&searcher, question, 2)?.0.len(), 2);

    cleanup_workspace(&root);
    Ok(())
}
