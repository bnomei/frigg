//! Regex resource limits, typed failures, and line-wise semantics during whole-file scans.

use super::*;

#[test]
fn regex_search_returns_sorted_deterministic_matches() -> FriggResult<()> {
    let root_a = temp_workspace_root("regex-search-sort-a");
    let root_b = temp_workspace_root("regex-search-sort-b");
    prepare_workspace(
        &root_a,
        &[
            ("zeta.txt", "needle zeta\n"),
            ("alpha.txt", "needle alpha\nnext needle\n"),
        ],
    )?;
    prepare_workspace(&root_b, &[("beta.txt", "beta needle\n")])?;

    let config = FriggConfig::from_workspace_roots(vec![root_b.clone(), root_a.clone()])?;
    let searcher = TextSearcher::new(config);
    let query = SearchTextQuery {
        query: r"needle\s+\w+".to_owned(),
        path_regex: None,
        limit: 100,
    };

    let first = searcher.search_regex(query.clone(), None)?;
    let second = searcher.search_regex(query, None)?;
    assert_eq!(first, second);
    assert_eq!(
        first,
        vec![
            text_match("repo-002", "alpha.txt", 1, 1, 12, "needle alpha"),
            text_match("repo-002", "zeta.txt", 1, 1, 11, "needle zeta"),
        ]
    );

    cleanup_workspace(&root_a);
    cleanup_workspace(&root_b);
    Ok(())
}

#[test]
fn regex_search_applies_repository_and_path_filters() -> FriggResult<()> {
    let root_a = temp_workspace_root("regex-search-filter-a");
    let root_b = temp_workspace_root("regex-search-filter-b");
    prepare_workspace(
        &root_a,
        &[
            ("src/lib.rs", "needle 123\n"),
            ("README.md", "needle docs\n"),
        ],
    )?;
    prepare_workspace(
        &root_b,
        &[
            ("src/main.rs", "needle 999\n"),
            ("README.md", "needle docs\n"),
        ],
    )?;

    let config = FriggConfig::from_workspace_roots(vec![root_a.clone(), root_b.clone()])?;
    let searcher = TextSearcher::new(config);
    let query =
        SearchTextQuery {
            query: r"needle\s+\d+".to_owned(),
            path_regex: Some(Regex::new(r"^src/.*\.rs$").map_err(|err| {
                FriggError::InvalidInput(format!("invalid test path regex: {err}"))
            })?),
            limit: 10,
        };

    let matches = searcher.search_regex(query, Some("repo-002"))?;
    assert_eq!(
        matches,
        vec![text_match(
            "repo-002",
            "src/main.rs",
            1,
            1,
            10,
            "needle 999"
        )]
    );

    cleanup_workspace(&root_a);
    cleanup_workspace(&root_b);
    Ok(())
}

#[test]
fn regex_search_of_whole_files_matches_within_lines() -> FriggResult<()> {
    let text = "needle first\r\nneedle\n\n  needle needle \r\nneedle 10\n20 end\nñeedle\tx\n\
                a\rneedle\nend needle";
    let root = temp_workspace_root("regex-search-lines");
    // Neither the byte order mark nor the last line end is part of a line.
    prepare_workspace(
        &root,
        &[
            ("a.txt", text),
            ("b.txt", &format!("\u{feff}{text}\n")),
            ("empty.txt", ""),
        ],
    )?;
    let searcher = TextSearcher::new(FriggConfig::from_workspace_roots(vec![root.clone()])?);

    for pattern in [
        r"needle\s+\d+",
        r"needle\s*",
        r"^\s*needle",
        r"needle$",
        r"[^a-z]+",
        r"(?s)needle.*",
        r"\Aneedle",
        r"needle\z",
        r"^$",
        r"\s+$",
        r"(?i)NEEDLE",
        r"\bn|\B.$",
        r"x*",
        r"needle\n",
        r"10\s20",
        r"(?m)^(needle|end)$",
        r"(?-u:\s)needle",
    ] {
        let line_pattern = Regex::new(pattern).expect("pattern");
        let mut expected = Vec::new();
        for path in ["a.txt", "b.txt"] {
            for (line, content) in (1..).zip(text.lines()) {
                expected.extend(line_pattern.find_iter(content).map(|found| {
                    text_match(
                        "repo-001",
                        path,
                        line,
                        found.start() + 1,
                        found.len(),
                        content,
                    )
                }));
            }
        }
        let query = SearchTextQuery {
            query: pattern.to_owned(),
            path_regex: None,
            limit: 1000,
        };
        assert_eq!(searcher.search_regex(query, None)?, expected, "{pattern}");
    }

    cleanup_workspace(&root);
    Ok(())
}

#[test]
fn text_search_finds_text_that_is_not_in_the_bytes_of_a_file() -> FriggResult<()> {
    let root = temp_workspace_root("text-search-decoded");
    // The comment becomes spaces, and the invalid byte a replacement character.
    prepare_workspace(&root, &[("notes.md", "<!-- x -->needle\n")])?;
    fs::write(root.join("latin.txt"), b"caf\xe9 needle\n").map_err(FriggError::Io)?;
    let searcher = TextSearcher::new(FriggConfig::from_workspace_roots(vec![root.clone()])?);

    for (query, path, column) in [
        ("   needle", "notes.md", 8),
        ("caf\u{fffd}", "latin.txt", 1),
    ] {
        let query = SearchTextQuery {
            query: query.to_owned(),
            path_regex: None,
            limit: 10,
        };
        for found in [
            searcher.search_literal(query.clone(), None)?,
            searcher.search_regex(query.clone(), None)?,
        ] {
            let places = found.iter().map(|row| (row.path.as_str(), row.column));
            assert!(places.eq([(path, column)]), "{}: {found:?}", query.query);
        }
    }

    cleanup_workspace(&root);
    Ok(())
}

#[test]
fn regex_search_keeps_repeated_literal_quantifier_matches() -> FriggResult<()> {
    let root = temp_workspace_root("regex-repeated-quantifier");
    prepare_workspace(
        &root,
        &[("src/lib.rs", "abbc\nabc\n"), ("src/other.rs", "noise\n")],
    )?;

    let config = FriggConfig::from_workspace_roots(vec![root.clone()])?;
    let searcher = TextSearcher::new(config);
    let query = SearchTextQuery {
        query: r"ab{2}c".to_owned(),
        path_regex: None,
        limit: 20,
    };

    let matches = searcher.search_regex_with_filters(query, SearchFilters::default())?;
    assert_eq!(
        matches,
        vec![text_match("repo-001", "src/lib.rs", 1, 1, 4, "abbc")]
    );

    cleanup_workspace(&root);
    Ok(())
}

#[test]
fn regex_search_rejects_invalid_pattern_with_typed_error() -> FriggResult<()> {
    let compile_error = compile_safe_regex("(unterminated");
    assert!(matches!(
        compile_error,
        Err(RegexSearchError::InvalidRegex(_))
    ));

    let root = temp_workspace_root("regex-search-invalid");
    prepare_workspace(&root, &[("a.txt", "text\n")])?;
    let config = FriggConfig::from_workspace_roots(vec![root.clone()])?;
    let searcher = TextSearcher::new(config);
    let query = SearchTextQuery {
        query: "(unterminated".to_owned(),
        path_regex: None,
        limit: 10,
    };

    let search_error = searcher
        .search_regex(query, None)
        .expect_err("invalid regex pattern should fail");
    let error_message = search_error.to_string();
    assert!(
        error_message.contains("regex_invalid_pattern"),
        "unexpected regex invalid error: {error_message}"
    );

    cleanup_workspace(&root);
    Ok(())
}

#[test]
fn regex_search_rejects_abusive_pattern_length_with_typed_error() {
    let abusive = "a".repeat(MAX_REGEX_PATTERN_BYTES + 1);
    let result = compile_safe_regex(&abusive);
    assert!(matches!(
        result,
        Err(RegexSearchError::PatternTooLong { .. })
    ));
}

#[test]
fn security_regex_search_rejects_abusive_alternations_with_typed_error() {
    let terms = (0..(MAX_REGEX_ALTERNATIONS + 2))
        .map(|index| format!("term{index}"))
        .collect::<Vec<_>>();
    let abusive = terms.join("|");
    let result = compile_safe_regex(&abusive);
    assert!(matches!(
        result,
        Err(RegexSearchError::TooManyAlternations { .. })
    ));
}

#[test]
fn security_regex_search_rejects_abusive_groups_with_typed_error() {
    let abusive = "(needle)".repeat(MAX_REGEX_GROUPS + 1);
    let result = compile_safe_regex(&abusive);
    assert!(matches!(
        result,
        Err(RegexSearchError::TooManyGroups { .. })
    ));
}

#[test]
fn security_regex_search_rejects_abusive_quantifiers_with_typed_error() {
    let abusive = "needle+".repeat(MAX_REGEX_QUANTIFIERS + 1);
    let result = compile_safe_regex(&abusive);
    assert!(matches!(
        result,
        Err(RegexSearchError::TooManyQuantifiers { .. })
    ));
}

#[test]
fn security_regex_search_maps_abuse_to_typed_invalid_input_error() -> FriggResult<()> {
    let root = temp_workspace_root("security-regex-abuse");
    prepare_workspace(&root, &[("src/lib.rs", "needle 1\n")])?;
    let config = FriggConfig::from_workspace_roots(vec![root.clone()])?;
    let searcher = TextSearcher::new(config);
    let abusive = "needle+".repeat(MAX_REGEX_QUANTIFIERS + 1);
    let query = SearchTextQuery {
        query: abusive,
        path_regex: None,
        limit: 5,
    };

    let error = searcher
        .search_regex(query, None)
        .expect_err("abusive regex should fail with typed invalid-input error");
    assert!(
        error.to_string().contains("regex_too_many_quantifiers"),
        "unexpected abuse regex error: {error}"
    );

    cleanup_workspace(&root);
    Ok(())
}
