//! Python reference and call precision when several signatures share a body or a
//! receiver's type is unknown.

use super::*;

#[test]
fn python_unknown_receivers_offer_same_file_fields_only_as_candidates() {
    let source = "class PageLinks:
    def __init__(self):
        self.ids = set()
        self.references = []
        self.name = ''
        self.slug = ''
def check_links(pages):
    for target, page in pages.items():
        for reference in page.references:
            if reference not in pages[target].ids:
                print(page.name, page.slug, page.owner, 'page.ids')
";
    let other = "class Other:
    def __init__(self):
        self.slug = ''
        self.owner = ''
";
    let path = "pages.py";
    with_indexed_files(&[(path, source), ("other.py", other)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let hits = runtime
            .block_on(
                server.search_text(Parameters(crate::mcp::types::SearchTextParams {
                    query: "references|ids|name|slug|owner".into(),
                    pattern_type: Some(crate::mcp::types::SearchPatternType::Regex),
                    ..Default::default()
                })),
            )
            .expect("search for attributes")
            .0;
        for (name, line, declaration) in [
            ("references", 9, Some(4)),
            ("ids", 10, Some(3)),
            ("name", 11, None),  // common built-in attribute
            ("slug", 11, None),  // two classes declare it
            ("owner", 11, None), // declared only in another file
            ("ids", 11, None),   // string literal
        ] {
            let column = column_of(source, line, name);
            let hit = hits
                .matches
                .iter()
                .find(|hit| hit.path == path && hit.line == line && hit.column == column)
                .expect("attribute hit");
            if let Some(at) = declaration {
                let refs = runtime
                    .block_on(server.find_references(Parameters(FindReferencesParams {
                        path: Some(path.into()),
                        line: Some(at),
                        column: Some(column_of(source, at, name)),
                        ..Default::default()
                    })))
                    .expect("reverse lookup")
                    .0;
                assert!(refs.matches.iter().any(|row| row.path == path
                    && row.line == line
                    && row.column == column
                    && row.precision.as_deref() == Some("heuristic")));
            }
            for params in [
                GoToDefinitionParams {
                    path: Some(path.into()),
                    line: Some(line),
                    column: Some(column),
                    ..Default::default()
                },
                GoToDefinitionParams {
                    target: hit.target_ref.clone(),
                    ..Default::default()
                },
            ] {
                let answer = runtime
                    .block_on(server.go_to_definition(Parameters(params)))
                    .expect("definition lookup")
                    .0;
                assert!(answer.matches.is_empty() && !answer.completeness.complete);
                let selection = answer.target_selection.expect("selection");
                assert_eq!(selection.symbol_query, name);
                assert!(selection.selected_stable_symbol_id.is_none());
                let Some(at) = declaration else {
                    assert!(selection.candidates.is_empty(), "{name} at {line}");
                    continue;
                };
                assert_eq!(answer.mode, NavigationMode::UnavailableNoPrecise);
                assert_eq!(
                    answer.recovery.error_code.as_deref(),
                    Some("DISAMBIGUATION_REQUIRED")
                );
                assert_eq!(selection.candidates.len(), 1);
                let field = &selection.candidates[0];
                assert_eq!(field.container.as_deref(), Some("PageLinks"));
                assert_eq!(field.symbol, name);
                assert_eq!(field.kind, "field");
                assert_eq!(field.path, path);
                assert_eq!((field.line, field.column), (at, Some(14)));
            }
        }
    });
}

#[test]
fn python_literals_do_not_borrow_references_from_interpolations() {
    let source = "passed = 3\ndef report(values):\n    print(f'{passed} passed {values[0]:{passed}.1f}')  # passed\n";
    with_indexed_files(&[("summary.py", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let hits = runtime
            .block_on(
                server.search_text(Parameters(crate::mcp::types::SearchTextParams {
                    query: "passed|1f|0".into(),
                    pattern_type: Some(crate::mcp::types::SearchPatternType::Regex),
                    ..Default::default()
                })),
            )
            .expect("search")
            .0;
        assert_eq!(hits.matches.len(), 7);
        for hit in hits.matches.iter().filter(|hit| hit.line == 3) {
            let text = &source.lines().nth(2).expect("format line")[hit.column - 1..];
            for question in [
                json!({"target": hit.target_ref}),
                json!({"path":hit.path, "line":hit.line, "column":hit.column}),
            ] {
                let answers = navigation_answers(server, &question);
                if text.starts_with("passed}") {
                    assert_eq!(answers[0].1["matches"][0]["line"], 1);
                    continue;
                }
                for (tool, answer) in answers {
                    assert_eq!(
                        answer["target_selection"]["status"], "unresolved",
                        "{tool} {question}"
                    );
                    let expected = text
                        .split(|c: char| !c.is_ascii_alphanumeric())
                        .next()
                        .expect("token");
                    assert_eq!(answer["target_selection"]["symbol_query"], expected);
                    assert_eq!(answer["matches"], json!([]), "{tool} {question}");
                }
            }
        }
    });
}

#[test]
fn python_overload_targets_share_the_body_but_signatures_are_not_calls() {
    let source = "from typing import overload
@overload
def convert(
    value: int,
) -> int: ...
@overload
def convert(value: str) -> str: ...
@overload
def convert(value: float) -> float: ...
def convert(value): return convert(0) if value else value
def run(): return convert('x')
";
    let other = "def convert(value): return value\nconvert(2)\n";
    with_indexed_files(&[("values.py", source), ("other.py", other)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let hits = runtime
            .block_on(server.search_symbol(Parameters(SearchSymbolParams {
                query: "convert".into(),
                path_regex: Some("^values[.]py$".into()),
                path_class: Some(crate::mcp::types::SearchSymbolPathClass::Runtime),
                ..Default::default()
            })))
            .expect("search overloads")
            .0
            .matches;
        assert_eq!(hits.len(), 4);
        let body = hits
            .iter()
            .find(|hit| hit.line == 10)
            .expect("implementation");
        let id = body.stable_symbol_id.as_deref().expect("body identity");
        let direct = json!({"symbol":"convert", "path":"values.py", "line":3, "column":5});
        let targets = hits.iter().map(|hit| json!({"target":hit.target_ref}));
        for question in std::iter::once(direct).chain(targets) {
            for (tool, answer) in navigation_answers(server, &question) {
                let rows = answer["matches"].as_array().expect("matches");
                match tool {
                    "go_to_definition" | "find_declarations" => {
                        assert_eq!(rows.len(), 1);
                        assert_eq!(rows[0]["path"], "values.py");
                        assert_eq!(rows[0]["line"], 10);
                        assert_eq!(rows[0]["column"], 5);
                    }
                    "find_references" => {
                        let refs = rows.iter().filter(|row| row["match_kind"] == "reference");
                        let lines = refs.map(|row| row["line"].as_u64().expect("line"));
                        assert_eq!(lines.collect::<Vec<_>>(), [3, 7, 9, 10, 11]);
                    }
                    "incoming_calls" | "outgoing_calls" => {
                        assert_eq!(answer["target_selection"]["selected_stable_symbol_id"], id);
                        let lines = rows
                            .iter()
                            .map(|row| row["call_line"].as_u64().expect("call"));
                        let expected: &[u64] = if tool == "incoming_calls" {
                            &[10, 11]
                        } else {
                            &[10]
                        };
                        assert_eq!(lines.collect::<Vec<_>>(), expected, "{tool} {question}");
                    }
                    _ => continue,
                }
                assert_eq!(answer["mode"], "precise", "{tool} {question}");
            }
        }
    });
}

#[test]
fn python_calls_without_a_type_count_as_guesses_for_the_only_symbol_with_the_name() {
    let workspace_root = temp_workspace_root("own-python-index");
    let bin_dir = temp_workspace_root("own-python-index-bin");
    fs::create_dir_all(&bin_dir).expect("failed to create fake bin dir");
    for (path, contents) in [
        (
            "cache.py",
            "class Cache:\n    def fetch_mask(self):\n        return 1\n\n\
             class Fast(Cache):\n    def close(self):\n        pass\n\n\
             class Other:\n    def close(self):\n        pass\n    \
             def split(self):\n        pass\n\n\
             def refresh(mask):\n    pass\n\ndef renew(e):\n    refresh(e)\n",
        ),
        (
            "app.py",
            "from cache import Cache\n\ndef run(first, second):\n    first.fetch_mask()\n    \
             second.close()\n    second.split()\n    first.show(fetch_mask=1)\n\n\
             def typed(cache: Cache):\n    cache.fetch_mask()\n",
        ),
        // `tool.py` depends on `cache.py` only through `app.py`.
        (
            "tool.py",
            "from app import run\n\ndef check(value):\n    run(value, value)\n    \
             value.fetch_mask()\n",
        ),
        ("elsewhere.py", "def look(value):\n    value.fetch_mask()\n"),
    ] {
        fs::write(workspace_root.join(path), contents).expect("failed to write fixture");
    }
    with_fake_precise_generator_path(&bin_dir, || {
        let server = FriggMcpServer::new(
            FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
                .expect("workspace root must produce valid config"),
        );
        let workspace = server.known_workspaces().remove(0);
        server
            .adopt_workspace(&workspace, true)
            .expect("server should adopt known workspace");
        generate_for_command_line(&server, &workspace.repository_id, &[]);

        let runtime = tokio::runtime::Runtime::new().expect("runtime should start");
        macro_rules! ask {
            ($tool:ident, $params:ident, $line:expr, $column:expr) => {{
                let params = $params {
                    path: Some("cache.py".to_owned()),
                    line: Some($line),
                    column: Some($column),
                    ..Default::default()
                };
                let response = runtime.block_on(server.$tool(Parameters(params)));
                response.expect("there should be an answer").0
            }};
        }
        let references = |line: usize, column: usize| {
            let response = ask!(find_references, FindReferencesParams, line, column);
            assert_eq!(response.mode, NavigationMode::PrecisePartial);
            assert_eq!(response.total_matches, response.matches.len());
            let places = response.matches.into_iter();
            let places = places.map(|found| {
                let precision = found.precision.unwrap_or_default();
                format!("{}:{} {precision}", found.path, found.line)
            });
            places.collect::<Vec<_>>()
        };
        assert_eq!(
            references(2, 9),
            [
                "app.py:10 precise",
                "cache.py:2 precise",
                "app.py:4 heuristic",
                "tool.py:5 heuristic"
            ]
        );
        // Two classes define `close`, and `split` could also be `str.split`.
        assert_eq!(references(6, 9), ["cache.py:6 precise"]);
        assert_eq!(references(12, 9), ["cache.py:12 precise"]);

        let empty = ask!(incoming_calls, IncomingCallsParams, 6, 9);
        assert_eq!(empty.mode, NavigationMode::PrecisePartial);
        assert!(empty.matches.is_empty());
        let suggestions = json!(empty.recovery.next_actions);
        assert!(
            suggestions
                .as_array()
                .expect("actions")
                .iter()
                .any(|action| {
                    action["tool"] == "search_text"
                        && action["arguments"]["query"] == "Fast.close("
                        && action["arguments"]["repository_id"] == workspace.repository_id
                })
        );

        let callers = ask!(incoming_calls, IncomingCallsParams, 2, 9);
        assert_eq!(callers.mode, NavigationMode::PrecisePartial);
        assert!(callers.recovery.error_code.is_none());
        let refs = ask!(find_references, FindReferencesParams, 2, 9);
        for recovery in [callers.recovery, refs.recovery] {
            let actions = json!(recovery.next_actions);
            let retry = actions
                .as_array()
                .expect("navigation follow-ups")
                .iter()
                .find(|action| action["tool"] == "search_text")
                .expect("check for uses outside the partial graph");
            assert_eq!(retry["arguments"]["query"], "fetch_mask");
            assert_eq!(retry["arguments"]["word"], true);
            assert_eq!(retry["arguments"]["repository_id"], workspace.repository_id);
            assert!(retry["arguments"]["path_regex"].is_null());
        }
        let callers = callers.matches.into_iter();
        let callers = callers.map(|call| (call.source_symbol, call.precision.unwrap_or_default()));
        assert_eq!(
            callers.collect::<Vec<_>>(),
            [
                ("typed", "precise"),
                ("run", "heuristic"),
                ("check", "heuristic")
            ]
            .map(|(name, precision)| (name.to_owned(), precision.to_owned()))
        );

        // The parameter `e` also occurs inside the callee name `refresh`.
        let calls = ask!(outgoing_calls, OutgoingCallsParams, 18, 5).matches;
        let names = calls.into_iter().map(|call| call.target_symbol);
        assert_eq!(names.collect::<Vec<_>>(), ["refresh"]);

        // A parameter annotation is not an implementation.
        let implementations = ask!(find_implementations, FindImplementationsParams, 1, 7).matches;
        let names = implementations.into_iter().map(|found| found.symbol);
        assert_eq!(names.collect::<Vec<_>>(), ["Fast"]);
    });
    let _ = fs::remove_dir_all(workspace_root);
    let _ = fs::remove_dir_all(bin_dir);
}
