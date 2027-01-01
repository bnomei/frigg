//! Rattle symbol identity across module aliases and the boundary between executable
//! code, contracts, and proof text.

use super::*;

#[cfg(unix)]
#[test]
fn navigation_through_a_workspace_symlink_uses_the_indexed_file() {
    let files = [
        ("src/lib.rt", "mod io;\nmod fmt;\n"),
        (
            "src/io.rt",
            "pub trait Write {}\nstruct Sink;\nimpl Write for Sink {}\n",
        ),
        (
            "src/fmt.rt",
            "pub trait Write {}\nstruct Buffer;\nimpl Write for Buffer {}\n",
        ),
    ];
    with_indexed_files(&files, |server| {
        let workspace = &server.known_workspaces()[0];
        std::os::unix::fs::symlink("src/io.rt", workspace.root.join("alias.rt")).expect("alias");
        // Rattle module links are resolver inputs. Adding one invalidates the old graph.
        generate_for_command_line(server, &workspace.repository_id, &["alias.rt".into()]);
        let answers = navigation_answers(server, &json!({"path":"alias.rt","line":1,"column":12}));
        for (tool, answer) in answers {
            let lines: &[u64] = match tool {
                "go_to_definition" | "find_declarations" => &[1],
                "find_implementations" => &[3],
                "find_references" => &[1, 3],
                _ => continue,
            };
            let rows = answer["matches"].as_array().expect("matches");
            assert_eq!(rows.len(), lines.len(), "{tool}: {answer}");
            for (row, &line) in rows.iter().zip(lines) {
                assert_eq!(row["path"], "src/io.rt", "{tool}");
                assert_eq!(row["line"], line, "{tool}");
                assert_eq!(row["precision"], "precise", "{tool}");
            }
        }
    });
}

#[test]
fn rattle_navigation_follows_program_imports_but_not_proof_text() {
    let path = "src/lib.rt";
    let source = "mod ledger;\n\
                  use ledger::post as record;\n\
                  ghost { from specs.Ledger use post };\n\
                  pub fn run()\n\
                  requires { post() } ensures { record() }\n\
                  {\n\
                      prove! { post() };\n\
                      record();\n\
                      missing::post();\n\
                  }\n";
    let files = [
        (path, source),
        ("src/ledger.rt", "pub fn post() {}\n"),
        ("src/lib.rs", "pub fn post() {}\n"),
    ];
    with_indexed_files(&files, |server| {
        let at = |line, name| json!({"path": path, "line": line, "column": column_of(source, line, name)});
        let answers = navigation_answers(server, &at(8, "record"));
        let matches = |tool| {
            answers
                .iter()
                .find(|(name, _)| *name == tool)
                .expect("navigation answer")
                .1["matches"]
                .as_array()
                .expect("navigation matches")
        };
        let definitions = matches("go_to_definition");
        assert_eq!(definitions.len(), 1);
        assert_eq!(definitions[0]["path"], "src/ledger.rt");
        assert_eq!(definitions[0]["precision"], "precise");
        let mut references = matches("find_references")
            .iter()
            .map(|hit| {
                (
                    hit["path"].as_str().expect("path"),
                    hit["line"].as_u64().expect("line"),
                    hit["column"].as_u64().expect("column"),
                )
            })
            .collect::<Vec<_>>();
        references.sort_unstable();
        assert_eq!(
            references,
            [
                ("src/ledger.rt", 1, 8),
                (path, 2, 13),
                (path, 2, 21),
                (path, 8, 1)
            ]
        );
        let callers = matches("incoming_calls");
        assert_eq!(callers.len(), 1);
        assert_eq!(callers[0]["source_symbol"], "run");
        assert_eq!(callers[0]["call_line"], 8);
        let run = navigation_answers(server, &at(4, "run"));
        let calls = run
            .iter()
            .find(|(name, _)| *name == "outgoing_calls")
            .expect("outgoing calls")
            .1["matches"]
            .as_array()
            .expect("call matches");
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0]["target_symbol"], "post");
        assert_eq!(calls[0]["call_line"], 8);
        for (line, name) in [
            (3, "post"),
            (5, "post"),
            (5, "record"),
            (7, "post"),
            (9, "post"),
        ] {
            for (tool, answer) in navigation_answers(server, &at(line, name)) {
                assert_eq!(
                    answer["matches"],
                    json!([]),
                    "{tool} at {line}:{name}: {answer}"
                );
            }
        }
    });
}

#[test]
fn rattle_contract_coverage_belongs_to_the_parameter_not_its_shadow() {
    let path = "lib.rt";
    let source = "fn pick(x: u8)\n\
                  requires x { x < 10 }\n\
                  ensures { let value = x in result ≡ value }\n\
                  { let x = x; use_it(x); }\n";
    with_indexed_files(&[(path, source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let hits = runtime
            .block_on(
                server.search_text(Parameters(crate::mcp::types::SearchTextParams {
                    query: "x".into(),
                    ..Default::default()
                })),
            )
            .expect("contract search")
            .0;
        let label = hits
            .matches
            .iter()
            .find(|hit| hit.line == 2 && hit.column == 10)
            .expect("label");
        for question in [
            json!({"target": label.target_ref}),
            json!({"path":path, "line":2, "column":10}),
        ] {
            for (tool, answer) in navigation_answers(server, &question) {
                assert_eq!(answer["matches"], json!([]), "{tool}: {question}");
                assert_eq!(answer["target_selection"]["symbol_query"], "x");
            }
        }
        for (line, column, complete, expected) in [
            (1, 9, false, vec![(2, 14), (4, 11)]),
            (2, 14, false, vec![(2, 14), (4, 11)]),
            (4, 7, true, vec![(4, 21)]),
        ] {
            let refs = runtime
                .block_on(server.find_references(Parameters(FindReferencesParams {
                    path: Some(path.into()),
                    line: Some(line),
                    column: Some(column),
                    include_definition: Some(false),
                    ..Default::default()
                })))
                .expect("references")
                .0;
            let sites: Vec<_> = refs.matches.iter().map(|m| (m.line, m.column)).collect();
            assert_eq!(sites, expected, "at {line}:{column}");
            assert_eq!(refs.completeness.complete, complete, "at {line}:{column}");
        }
    });
}
