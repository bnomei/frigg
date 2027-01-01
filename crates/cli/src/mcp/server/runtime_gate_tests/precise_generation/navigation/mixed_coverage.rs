//! Navigation in partially indexed workspaces. A matching name elsewhere in SCIP
//! does not establish coverage at the requested location.

use super::*;

const WITHOUT_TYPESCRIPT: &str = r#"{"precise": {"disabled_generators": ["typescript"]}}"#;

/// Rust, Go, and Ruby have SCIP coverage. TypeScript has only source outlines.
#[test]
fn a_place_is_not_answered_precisely_from_another_language() {
    let bin_dir = temp_workspace_root("no-generators");
    with_fake_precise_generator_path(&bin_dir, || {
        let workspace_root = temp_workspace_root("navigation-languages");
        let rust = "pub struct Wire;\nimpl Wire {\npub fn word(&self) {}\n\
                pub fn send(&self) { self.word(); flush(); }\n}\npub fn flush() { let tally = 1; drop(tally); }\n";
        let definition = |symbol: &str, line: usize| json!({"symbol": symbol, "range": [line, 5, 9], "symbol_roles": 1});
        let go_index = json!({"documents": [{
            "relative_path": "wire.go",
            "occurrences": [definition("go word().", 1), definition("go read().", 2),
                {"symbol": "local 1", "range": [3, 5, 10], "symbol_roles": 1},
                {"symbol": "local 1", "range": [4, 5, 10]}],
            "symbols": [{"symbol": "go word().", "display_name": "word", "kind": "function"},
                {"symbol": "go read().", "display_name": "read", "kind": "function"},
                {"symbol": "local 1", "display_name": "tally", "kind": "variable"}],
        }, {
            "relative_path": "tool.rb",
            "occurrences": [definition("rb send().", 0), {"symbol": "rb send().", "range": [2, 0, 4]}],
            "symbols": [{"symbol": "rb send().", "display_name": "send", "kind": "method"}],
        }]});
        for (path, contents) in [
            ("Cargo.toml", "[package]\nname = \"demo\"\n"),
            ("src/lib.rs", rust),
            (
                "wire.go",
                "package wire\nfunc word() {}\nfunc read() {\n\tvar tally = 1\n\t_ = tally\n}\n",
            ),
            (".frigg/scip/go.json", &go_index.to_string()),
            (".frigg/precise.json", WITHOUT_TYPESCRIPT),
            (
                "web/wire.ts",
                "export class Wire {\n  word(): void {}\n  read(): void {}\n}\n",
            ),
            (
                "web/host.ts",
                "import { Wire } from './wire';\nexport function run(wire: Wire) {\n  wire.word();\n  \
             wire.read();\n  wire.send();\n}\n",
            ),
            ("tests/flush.ts", "export function flush() {}\n"),
            ("NOTES.txt", "send\n"),
            ("tool.rb", "def  send\nend\nsend\n"),
        ] {
            let path = workspace_root.join(path);
            fs::create_dir_all(path.parent().expect("a file is in a directory"))
                .expect("failed to create a directory");
            fs::write(path, contents).expect("failed to write fixture");
        }
        let server = FriggMcpServer::new(
            FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
                .expect("workspace root must produce valid config"),
        );
        let workspace = server.known_workspaces().remove(0);
        server
            .adopt_workspace(&workspace, true)
            .expect("server should adopt known workspace");
        generate_for_command_line(&server, &workspace.repository_id, &[]);

        let defined_in = |tool: &str, answer: &Value| {
            let rows = answer["matches"].as_array().cloned().unwrap_or_default();
            let is_definition =
                |row: &Value| tool != "find_references" || row["match_kind"] == "definition";
            rows.iter()
                .find(|row| is_definition(row))
                .map(|row| row["path"].clone())
        };
        let place = |path: &str, line: usize, column: usize| json!({"path": path, "line": line, "column": column});
        for (question, file) in [
            // Prefer a TypeScript declaration over indexed namesakes.
            (place("web/host.ts", 3, 8), "web/wire.ts"),
            (place("web/host.ts", 4, 8), "web/wire.ts"),
            (
                json!({"symbol": "word", "path": "web/host.ts"}),
                "web/wire.ts",
            ),
            // A Rust match for a TypeScript use is only a guess.
            (place("web/host.ts", 5, 8), "src/lib.rs"),
            (
                json!({"symbol": "send", "path": "web/host.ts"}),
                "src/lib.rs",
            ),
            (place("NOTES.txt", 1, 1), "src/lib.rs"),
        ] {
            for (tool, answer) in navigation_answers(&server, &question) {
                assert_eq!(answer["mode"], "heuristic_no_precise", "{tool} {question}");
                assert_eq!(
                    answer["completeness"]["complete"], false,
                    "{tool} {question}"
                );
                if !tool.ends_with("calls") && tool != "find_implementations" {
                    assert_eq!(
                        defined_in(tool, &answer),
                        Some(json!(file)),
                        "{tool} {question}"
                    );
                }
            }
        }
        for (question, file) in [
            (place("src/lib.rs", 4, 28), "src/lib.rs"),
            (
                json!({"symbol": "word", "path": "src/lib.rs"}),
                "src/lib.rs",
            ),
            (json!({"symbol": "word", "path": "wire.go"}), "wire.go"),
            (json!({"symbol": "send"}), "src/lib.rs"),
        ] {
            let (tool, answer) = navigation_answers(&server, &question).remove(2);
            assert_eq!(answer["mode"], "precise", "{tool} {question}");
            assert_eq!(
                defined_in(tool, &answer),
                Some(json!(file)),
                "{tool} {question}"
            );
        }

        // External SCIP can cover Ruby without a built-in resolver.
        let (tool, answer) = navigation_answers(&server, &place("tool.rb", 3, 1)).remove(0);
        assert_eq!(answer["mode"], "precise");
        assert_eq!(defined_in(tool, &answer), Some(json!("tool.rb")));

        let runtime = tokio::runtime::Runtime::new().expect("runtime should start");
        // The result handle must retain the TypeScript target despite the indexed Go namesake.
        let found = SearchSymbolParams {
            query: "read".to_owned(),
            path_regex: Some("[.]ts$".to_owned()),
            ..Default::default()
        };
        let found = runtime.block_on(server.search_symbol(Parameters(found)));
        let found = found
            .expect("the method should be found")
            .0
            .matches
            .remove(0);
        for (tool, answer) in navigation_answers(&server, &json!({"target": found.target_ref})) {
            assert_eq!(answer["mode"], "heuristic_no_precise", "{tool} of a result");
        }
        // Without a file hint, a local name can match both languages.
        for (question, files) in [
            (
                json!({"symbol": "tally", "path": "src/lib.rs"}),
                &["src/lib.rs"][..],
            ),
            (json!({"symbol": "tally", "path": "wire.go"}), &["wire.go"]),
            (json!({"symbol": "tally"}), &["src/lib.rs", "wire.go"]),
        ] {
            let params = serde_json::from_value(question.clone()).expect("a question is valid");
            let variables = runtime.block_on(server.find_references(Parameters(params)));
            let variables = variables.expect("the variable should be found").0.matches;
            let found = variables.iter().map(|row| row.path.as_str());
            let found = found.collect::<std::collections::BTreeSet<_>>();
            assert!(found.into_iter().eq(files.iter().copied()), "{question}");
        }
        // The unindexed test namesake limits `flush` coverage even with runtime-only selection.
        for (symbol, mode) in [
            ("flush", NavigationMode::PrecisePartial),
            ("send", NavigationMode::Precise),
        ] {
            let impact = ImpactBundleParams {
                symbol: symbol.to_owned(),
                ..Default::default()
            };
            let impact = runtime.block_on(server.impact_bundle(Parameters(impact)));
            let impact = impact.expect("there should be an answer").0;
            assert_eq!(impact.incoming_calls_mode, mode);
        }

        let _ = fs::remove_dir_all(workspace_root);
    });
}

const RUST_OF_PLACES: &str = "pub struct Wire { size: u32, part: u8 }\nimpl Wire {\n\
    pub fn send(&self) { let size = self.size; drop(size) }\n}\npub fn size() { let wire = 1; let drain = wire; drop(drain) }\nmod extra;\n";
const GO_OF_PLACES: &str = "package wire\ntype Wire struct { size int }\n\
    func (w *Wire) Send() { w.size = 1; w.fill() }\n\
    func (w *Wire) fill() { drain(w); print(\"size\"); Println(nil) }\n\
    func Idle() {\n\n}\nfunc size() { w := 1 }\nfunc init() {}\nfunc init() {}\n";

const GO_OUTSIDE_INDEX: &str =
    "package wire\n\nfunc drain(w *Wire) {}\nfunc Println() {}\nfunc Idle() { fill() }\n";

/// Mixed coverage: built-in Rust, partial external Go, and unindexed TypeScript.
fn server_with_an_index_of_another_tool(label: &str) -> (PathBuf, FriggMcpServer) {
    let workspace_root = temp_workspace_root(label);
    let occurrence = |line: usize, text: &str, length: usize, symbol: &str, roles: u32| {
        let start = column_of(GO_OF_PLACES, line, text) - 1;
        json!({"symbol": symbol, "range": [line - 1, start, start + length], "symbol_roles": roles})
    };
    let symbol = |symbol: &str, name: &str, kind: &str| json!({"symbol": symbol, "display_name": name, "kind": kind});
    let one_function = |path: &str, name: &str| {
        json!({
            "relative_path": path,
            "occurrences": [{"symbol": name, "range": [1, 5, 9], "symbol_roles": 1}],
            "symbols": [symbol(name, "open", "function")],
        })
    };
    let go_index = json!({"documents": [{
        "relative_path": "wire.go",
        "occurrences": [
            // Some indexes give a module the range of its whole file.
            {"symbol": "go wire/", "range": [0, 0, 7, 22], "symbol_roles": 1},
            occurrence(2, "Wire", 4, "go Wire#", 1),
            occurrence(2, "size", 4, "go Wire#size.", 1),
            occurrence(3, "w *", 1, "local 1", 1),
            occurrence(3, "Send", 4, "go Wire#Send().", 1),
            occurrence(3, "w.size", 1, "local 1", 0),
            occurrence(3, "size", 4, "go Wire#size.", 0),
            occurrence(3, "fill", 4, "go Wire#fill().", 0),
            occurrence(4, "fill", 4, "go Wire#fill().", 1),
            occurrence(4, "Println", 7, "go fmt/Println().", 0),
            occurrence(5, "Idle", 4, "go Idle().", 1),
            occurrence(8, "size", 4, "go size().", 1),
            occurrence(9, "init", 4, "go init().", 1),
            occurrence(10, "init", 4, "go init().", 1),
        ],
        "symbols": [
            symbol("go wire/", "wire", "module"),
            symbol("go Wire#", "Wire", "struct"),
            symbol("go Wire#size.", "size", "field"),
            symbol("local 1", "w", "variable"),
            symbol("go Wire#Send().", "Send", "method"),
            symbol("go Wire#fill().", "fill", "method"),
            symbol("go fmt/Println().", "Println", "function"),
            symbol("go Idle().", "Idle", "function"),
            symbol("go size().", "size", "function"),
            symbol("go init().", "init", "function"),
        ],
    }, one_function("one/open.go", "go one/open()."),
        // Both platform-specific definitions share one SCIP identity.
        one_function("two/open_unix.go", "go two/open()."),
        one_function("two/open_windows.go", "go two/open()."),
    ]});
    for (path, contents) in [
        ("Cargo.toml", "[package]\nname = \"demo\"\n"),
        ("src/lib.rs", RUST_OF_PLACES),
        (
            "src/extra.rs",
            "pub struct Part { wide: u8 }\npub struct Page { wide: u8 }\n",
        ),
        ("wire.go", GO_OF_PLACES),
        ("drain.go", GO_OUTSIDE_INDEX),
        ("one/open.go", "package one\nfunc open() {}\n"),
        ("two/open_unix.go", "package two\nfunc open() {}\n"),
        ("two/open_windows.go", "package two\nfunc open() {}\n"),
        (".frigg/precise.json", WITHOUT_TYPESCRIPT),
        (
            "web/app.ts",
            "class One { draw() {} }\nclass Two { draw() {} }\none.draw();\n",
        ),
        (".frigg/scip/go.json", &go_index.to_string()),
    ] {
        let path = workspace_root.join(path);
        fs::create_dir_all(path.parent().expect("a file is in a directory"))
            .expect("failed to create a directory");
        fs::write(path, contents).expect("failed to write fixture");
    }
    let server = FriggMcpServer::new(
        FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
            .expect("workspace root must produce valid config"),
    );
    let workspace = server.known_workspaces().remove(0);
    server
        .adopt_workspace(&workspace, true)
        .expect("server should adopt known workspace");
    generate_for_command_line(&server, &workspace.repository_id, &[]);
    (workspace_root, server)
}

#[test]
fn a_place_that_no_index_covers_is_answered_from_the_sources() {
    let bin_dir = temp_workspace_root("no-generators");
    with_fake_precise_generator_path(&bin_dir, || {
        let (workspace_root, server) = server_with_an_index_of_another_tool("navigation-uncovered");
        let mut questions = Vec::new();
        for (line, text) in [
            // Keywords, a string literal, and names without an indexed local definition.
            (2, "struct"),
            (3, "func"),
            (4, "drain"),
            (4, "size"),
            (4, "Println"),
            (4, "nil"),
            (6, ""),
        ] {
            let column = column_of(GO_OF_PLACES, line, text);
            questions.push(json!({"path": "wire.go", "line": line, "column": column}));
        }
        // The external index contains these names in `wire.go` but omits `drain.go`.
        for (line, text) in [(3, "Wire"), (5, "Idle"), (5, "fill")] {
            let column = column_of(GO_OUTSIDE_INDEX, line, text);
            questions.push(json!({"path": "drain.go", "line": line, "column": column}));
        }
        questions.push(json!({"symbol": "Idle", "path": "drain.go"}));
        for question in questions {
            for (tool, answer) in navigation_answers(&server, &question) {
                assert_eq!(answer["mode"], "heuristic_no_precise", "{tool} {question}");
                assert_eq!(
                    answer["completeness"]["complete"], false,
                    "{tool} {question}"
                );
            }
        }
        let place =
            json!({"path": "wire.go", "line": 4, "column": column_of(GO_OF_PLACES, 4, "drain")});
        let (_, definition) = navigation_answers(&server, &place).remove(0);
        assert_eq!(definition["matches"][0]["path"], "drain.go");

        let _ = fs::remove_dir_all(workspace_root);
    });
}

#[test]
fn every_navigation_tool_answers_about_the_symbol_at_a_place() {
    let bin_dir = temp_workspace_root("no-generators");
    with_fake_precise_generator_path(&bin_dir, || {
        let (workspace_root, server) = server_with_an_index_of_another_tool("navigation-places");
        // Tools without definition rows expose the target location in selection metadata.
        let about = |tool: &str, answer: &Value| {
            let rows = answer["matches"].as_array().cloned().unwrap_or_default();
            let has_definitions = !tool.ends_with("calls") && tool != "find_implementations";
            let is_definition =
                |row: &&Value| tool != "find_references" || row["match_kind"] == "definition";
            if let Some(row) = rows.iter().find(is_definition).filter(|_| has_definitions) {
                return (row["path"].clone(), row["line"].clone());
            }
            let selection = &answer["metadata"]["target_selection"];
            (
                selection["selected_path"].clone(),
                selection["selected_line"].clone(),
            )
        };
        for (path, source, line, text, defined_at) in [
            // `size` is a field here, not the same-named function.
            ("wire.go", GO_OF_PLACES, 3, "size", 2),
            ("wire.go", GO_OF_PLACES, 2, "size", 2),
            ("wire.go", GO_OF_PLACES, 3, "w.size", 3),
            ("wire.go", GO_OF_PLACES, 3, "fill", 4),
            ("src/lib.rs", RUST_OF_PLACES, 3, "size;", 1),
            ("src/lib.rs", RUST_OF_PLACES, 3, "size =", 3),
        ] {
            let place =
                json!({"path": path, "line": line, "column": column_of(source, line, text)});
            for (tool, answer) in navigation_answers(&server, &place) {
                assert_eq!(
                    about(tool, &answer),
                    (json!(path), json!(defined_at)),
                    "{tool} {place}"
                );
                let has_rows = matches!(
                    tool,
                    "go_to_definition" | "find_declarations" | "find_references"
                );
                if has_rows {
                    assert_eq!(answer["mode"], "precise", "{tool} {place}");
                }
            }
        }

        let place =
            json!({"path": "wire.go", "line": 3, "column": column_of(GO_OF_PLACES, 3, "size")});
        let mut answers = navigation_answers(&server, &place);
        let (_, outgoing) = answers.pop().expect("there are six answers");
        let (_, incoming) = answers.pop().expect("there are six answers");
        // Send assigns to size but only invokes fill.
        assert_eq!(incoming["matches"], json!([]));
        let fill =
            json!({"path": "wire.go", "line": 3, "column": column_of(GO_OF_PLACES, 3, "fill")});
        let calls = navigation_answers(&server, &fill);
        assert_eq!(calls[4].1["matches"][0]["source_symbol"], "Send");
        // A field or variable has no indexed body for outgoing call analysis.
        assert_eq!(outgoing["completeness"]["complete"], false);

        // The edit moves `size` to the stale index position of `Send`.
        let edited = format!("\n{GO_OF_PLACES}");
        fs::write(workspace_root.join("wire.go"), &edited).expect("failed to edit fixture");
        let place = json!({"path": "wire.go", "line": 3, "column": column_of(&edited, 3, "size")});
        for (tool, answer) in navigation_answers(&server, &place) {
            assert_eq!(answer["mode"], "heuristic_no_precise", "{tool} {place}");
        }

        let _ = fs::remove_dir_all(workspace_root);
    });
}

#[test]
fn a_name_beside_a_file_means_one_symbol_or_frigg_asks_back() {
    let bin_dir = temp_workspace_root("no-generators");
    with_fake_precise_generator_path(&bin_dir, || {
        let (workspace_root, server) = server_with_an_index_of_another_tool("navigation-names");
        let about = |answer: &Value| {
            let selection = &answer["metadata"]["target_selection"];
            json!([selection["selected_path"], selection["selected_line"]])
        };
        for (name, path, defined_in, line, uses) in [
            // Prefer exact Rust names over `Wire`, `Part`, or Go's `drain`.
            ("wire", "src/lib.rs", "src/lib.rs", 5, 2),
            ("drain", "src/lib.rs", "src/lib.rs", 5, 2),
            ("part", "src/extra.rs", "src/lib.rs", 1, 1),
            // Exact spelling in another file outranks a case-only match.
            ("wire", "src/extra.rs", "src/lib.rs", 5, 2),
            // Both `init` functions share a SCIP identity.
            ("init", "wire.go", "wire.go", 9, 2),
            // The file hint selects package `two`, not `one`.
            ("open", "two/open_windows.go", "two/open_windows.go", 2, 2),
        ] {
            let question = json!({"symbol": name, "path": path});
            for (tool, answer) in navigation_answers(&server, &question) {
                assert_eq!(
                    about(&answer),
                    json!([defined_in, line]),
                    "{tool} {question}"
                );
                if tool == "find_references" {
                    assert_eq!(answer["mode"], "precise", "{question}");
                    assert_eq!(answer["total_matches"], uses, "{question}");
                    let directory = path.split_once('/').map(|(directory, _)| directory);
                    let rows = answer["matches"].as_array().expect("there are rows").iter();
                    let mut paths = rows.filter_map(|row| row["path"].as_str());
                    assert!(paths.all(|it| it.starts_with(directory.unwrap_or_default())));
                }
            }
        }

        for (path, source, places) in [
            (
                "src/lib.rs",
                RUST_OF_PLACES,
                vec![(1, "size"), (3, "size ="), (5, "size")],
            ),
            ("wire.go", GO_OF_PLACES, vec![(2, "size"), (8, "size")]),
        ] {
            let places = places.into_iter();
            let places = places.map(|(line, text)| (line, column_of(source, line, text)));
            let places = places.collect::<Vec<_>>();
            let question = json!({"symbol": "size", "path": path});
            for (tool, answer) in navigation_answers(&server, &question) {
                let selection = &answer["target_selection"];
                assert_eq!(
                    selection["status"], "disambiguation_required",
                    "{tool} {question}"
                );
                assert_eq!(
                    answer["completeness"]["complete"], false,
                    "{tool} {question}"
                );
                let listed = selection["candidates"]
                    .as_array()
                    .expect("there are candidates");
                if tool == "go_to_definition" {
                    let actions = answer["next_actions"]
                        .as_array()
                        .expect("candidate choices")
                        .iter()
                        .filter(|action| action["tool"] == "go_to_definition")
                        .collect::<Vec<_>>();
                    assert_eq!(actions.len(), listed.len(), "{}", answer["next_actions"]);
                    for (action, candidate) in actions.iter().zip(listed) {
                        for key in ["repository_id", "symbol", "path", "line", "column"] {
                            assert_eq!(action["arguments"][key], candidate[key], "{key}");
                        }
                    }
                }
                let listed = listed.iter().map(|row| json!([row["line"], row["column"]]));
                assert_eq!(
                    listed.collect::<Vec<_>>(),
                    places.iter().map(|it| json!(it)).collect::<Vec<_>>()
                );
            }
            // Retrying a candidate location must work with or without the name.
            for (line, column) in places {
                let question = json!({"path": path, "line": line, "column": column});
                let mut with_name = question.clone();
                with_name["symbol"] = json!("size");
                for (tool, answer) in navigation_answers(&server, &with_name) {
                    let status = &answer["target_selection"]["status"];
                    assert_ne!(status, "disambiguation_required", "{tool} {with_name}");
                }
                for question in [question, with_name] {
                    let (_, definition) = navigation_answers(&server, &question).remove(0);
                    let rows = json!([[
                        definition["matches"][0]["line"],
                        definition["matches"][0]["column"]
                    ]]);
                    assert_eq!(rows, json!([[line, column]]), "{question}");
                    assert_eq!(definition["mode"], "precise", "{question}");
                }
            }
        }

        // A line hint disambiguates the name without selecting the enclosing declaration.
        for (name, path, line, mode) in [
            ("size", "src/lib.rs", 1, "precise"),
            ("size", "src/lib.rs", 5, "precise"),
            ("size", "wire.go", 2, "precise"),
            ("size", "wire.go", 8, "precise"),
            ("draw", "web/app.ts", 1, "heuristic_no_precise"),
            ("draw", "web/app.ts", 2, "heuristic_no_precise"),
        ] {
            let mut question = json!({"symbol": name, "path": path});
            for (tool, answer) in navigation_answers(&server, &question) {
                let status = &answer["target_selection"]["status"];
                assert_eq!(status, "disambiguation_required", "{tool} {question}");
            }
            question["line"] = json!(line);
            for (tool, answer) in navigation_answers(&server, &question) {
                assert_eq!(about(&answer), json!([path, line]), "{tool} {question}");
                if tool == "find_references" {
                    assert_eq!(answer["mode"], mode, "{question}");
                }
            }
        }
        // The module starts at line 1 even though its name appears only in the path.
        let question = json!({"symbol": "extra", "path": "src/extra.rs", "line": 1});
        for (tool, answer) in navigation_answers(&server, &question) {
            assert_eq!(about(&answer), json!(["src/extra.rs", 1]), "{tool}");
        }
        // The exact field name `part` outranks the struct `Part` even without a file hint.
        let question = json!({"symbol": "part"});
        for (tool, answer) in navigation_answers(&server, &question) {
            assert_eq!(about(&answer), json!(["src/lib.rs", 1]), "{tool}");
            if matches!(tool, "go_to_definition" | "find_references") {
                assert_eq!(answer["mode"], "precise", "{tool}");
            }
        }
        // Case-only matches are heuristic and retain the declaration's spelling.
        for (question, real, line) in [
            (json!({"symbol": "PART", "path": "src/lib.rs"}), "part", 1),
            (json!({"symbol": "DRAIN", "path": "src/lib.rs"}), "drain", 5),
            (json!({"symbol": "FILL"}), "fill", 4),
        ] {
            for (tool, answer) in navigation_answers(&server, &question) {
                let selected = &answer["metadata"]["target_selection"]["selected_symbol"];
                assert_eq!(answer["mode"], "heuristic_no_precise", "{tool} {question}");
                assert_eq!(
                    answer["completeness"]["complete"], false,
                    "{tool} {question}"
                );
                assert_eq!(selected, real, "{tool} {question}");
                assert_eq!(about(&answer)[1], line, "{tool} {question}");
            }
        }
        for (question, expected) in [
            (
                json!({"symbol": "SIZE", "path": "src/lib.rs"}),
                json!([["size", 1], ["size", 3], ["size", 5]]),
            ),
            (json!({"symbol": "PART"}), json!([["Part", 1], ["part", 1]])),
            // Distinct structs declare `wide`.
            (json!({"symbol": "wide"}), json!([["wide", 1], ["wide", 2]])),
        ] {
            for (tool, answer) in navigation_answers(&server, &question) {
                let listed = answer["target_selection"]["candidates"].as_array();
                let listed = listed.expect("there are candidates").iter();
                let listed = listed.map(|row| json!([row["symbol"], row["line"]]));
                assert_eq!(
                    json!(listed.collect::<Vec<_>>()),
                    expected,
                    "{tool} {question}"
                );
            }
        }

        // The line overrides a conflicting name, which must be reported to the caller.
        let question = json!({"symbol": "drain", "path": "src/lib.rs", "line": 3});
        let (_, answer) = navigation_answers(&server, &question).remove(2);
        assert_eq!(about(&answer), json!(["src/lib.rs", 3]));
        assert_eq!(answer["mode"], "precise_partial");
        assert_eq!(answer["completeness"]["complete"], false);
        assert_eq!(answer["metadata"]["symbol_not_in_line"], "drain");
        let hint = answer["correction_hint"].as_str().unwrap_or_default();
        assert!(hint.contains("`drain` is not in this line"), "{answer}");
        // Without SCIP, declaration cursors select their own method, while an ambiguous use
        // falls back to the first match. Supplying the name must not change either result.
        for (line, column, defined_in) in [(1, 13, 1), (2, 13, 2), (2, 17, 2), (3, 5, 1)] {
            let place = json!({"path": "web/app.ts", "line": line, "column": column});
            let mut with_name = place.clone();
            with_name["symbol"] = json!("draw");
            for question in [place, with_name] {
                for (tool, answer) in navigation_answers(&server, &question) {
                    let expected = json!(["web/app.ts", defined_in]);
                    assert_eq!(about(&answer), expected, "{tool} {question}");
                }
            }
        }

        let _ = fs::remove_dir_all(workspace_root);
    });
}

const RUST_WITH_NAMES_FROM_OUTSIDE: &str = "use std::collections::HashMap;\npub struct Sender;\n\
    impl Sender { pub fn insert(&self) {} }\npub fn run(map: &mut HashMap<u8, u8>, sender: &Sender) {\n\
    map.insert(1, 2);\nsender.insert();\nmap.insert(3, 4); map.insert(5, 6);\nmap.insert(7, 8); sender.insert();\nmissing().clear(); missing().insert();\n}\n";
const GO_WITH_NAMES_FROM_OUTSIDE: &str = "package wire\ntype Wire struct { Conn }\n\
    func (w *Wire) Send() { w.Write(1); Printf(2); lost(); Println(3) }\nfunc Printf() {}\n";
const BLADE_WITH_NAMES_FROM_OUTSIDE: &str = "{{ route('cart') }}\n{{ $price }}\n";

#[test]
fn a_name_from_outside_is_not_answered_with_a_namesake() {
    let bin_dir = temp_workspace_root("no-generators");
    with_fake_precise_generator_path(&bin_dir, || {
        let workspace_root = temp_workspace_root("navigation-outside");
        // SCIP escapes a space in a package name by doubling it.
        let at = |line: usize, text: &str, length: usize, symbol: &str, roles: u32| {
            let start = column_of(GO_WITH_NAMES_FROM_OUTSIDE, line, text) - 1;
            let symbol = format!("scip-go gomod my  {symbol}");
            json!({"symbol": symbol, "range": [line - 1, start, start + length], "symbol_roles": roles})
        };
        let described = |symbol: &str, name: &str| json!({"symbol": format!("scip-go gomod my  {symbol}"), "display_name": name});
        let go_index = json!({"documents": [{"relative_path": "wire.go", "symbols": [
            described("demo v1 Wire#", "Wire"),
            described("demo v1 Wire#Conn.", "Conn"),
            described("demo v1 Wire#Send().", "Send"),
            described("demo v1 Printf().", "Printf"),
        ], "occurrences": [
            at(2, "Wire", 4, "demo v1 Wire#", 1),
            // An embedded field is declared where its type is named.
            at(2, "Conn", 4, "demo v1 Wire#Conn.", 1),
            at(2, "Conn", 4, "net v1 Conn#", 0),
            at(3, "Send", 4, "demo v1 Wire#Send().", 1),
            at(3, "Write", 5, "net v1 Conn#Write().", 0),
            at(3, "Printf", 6, "fmt v1 Printf().", 0),
            // A missing definition in a partially indexed package need not be external.
            at(3, "lost", 4, "demo v2 lost().", 0),
            // An unindexed file declares `Println` locally.
            at(3, "Println", 7, "more v1 Println().", 0),
            at(4, "Printf", 6, "demo v1 Printf().", 1),
        ]}]});
        for (path, contents) in [
            ("Cargo.toml", "[package]\nname = \"demo\"\n"),
            ("src/lib.rs", RUST_WITH_NAMES_FROM_OUTSIDE),
            ("wire.go", GO_WITH_NAMES_FROM_OUTSIDE),
            ("more/more.go", "package more\nfunc Println() {}\n"),
            (".frigg/scip/go.json", &go_index.to_string()),
            (
                "app.py",
                "import json\n\ndef dumps():\n    pass\n\njson.dumps({})\n",
            ),
            (
                "app.lua",
                "local text = {}\nfunction text.format() end\nstring.format('')\nreturn text\n",
            ),
            ("write.ts", "function Write() {}\nfunction lost() {}\n"),
            (
                "app/Cart.php",
                "<?php\nclass Cart {\n    public $price;\n    function route() {}\n}\n",
            ),
            (
                "resources/views/cart.blade.php",
                BLADE_WITH_NAMES_FROM_OUTSIDE,
            ),
            (
                "stack.blood",
                "fn push() { }\nfn add(mut stack: Vec<u64>) { stack.push(1) }\n",
            ),
        ] {
            let path = workspace_root.join(path);
            fs::create_dir_all(path.parent().expect("a file is in a directory"))
                .expect("failed to create a directory");
            fs::write(path, contents).expect("failed to write fixture");
        }
        let server = FriggMcpServer::new(
            FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
                .expect("workspace root must produce valid config"),
        );
        let workspace = server.known_workspaces().remove(0);
        server
            .adopt_workspace(&workspace, true)
            .expect("server should adopt known workspace");
        generate_for_command_line(&server, &workspace.repository_id, &[]);

        let place = |path: &str, source: &str, line: usize, text: &str| json!({"path": path, "line": line, "column": column_of(source, line, text)});
        let rust = |line, text| place("src/lib.rs", RUST_WITH_NAMES_FROM_OUTSIDE, line, text);
        let go = |line, text| place("wire.go", GO_WITH_NAMES_FROM_OUTSIDE, line, text);
        let blade = |line, text| {
            let path = "resources/views/cart.blade.php";
            place(path, BLADE_WITH_NAMES_FROM_OUTSIDE, line, text)
        };
        // Expected use lines and call count require an identifiable external symbol.
        let inserts = Some((vec![5, 7, 7, 8], 4));
        for (question, name, is_sure, uses) in [
            (rust(1, "HashMap"), "HashMap", true, Some((vec![1, 4], 0))),
            (rust(5, "insert"), "insert", true, inserts.clone()),
            (
                json!({"symbol": "insert", "path": "src/lib.rs", "line": 5}),
                "insert",
                true,
                inserts.clone(),
            ),
            (
                json!({"symbol": "insert", "path": "src/lib.rs", "line": 7}),
                "insert",
                true,
                inserts,
            ),
            (rust(9, "clear"), "clear", true, None),
            (go(3, "Write"), "Write", true, Some((vec![3], 1))),
            (go(3, "Printf"), "Printf", true, Some((vec![3], 1))),
            (blade(1, "route"), "route", true, None),
            // A view component may supply this property to the template.
            (blade(2, "$price"), "$price", false, None),
            (
                json!({"path": "stack.blood", "line": 2, "column": 37}),
                "push",
                true,
                None,
            ),
            (
                json!({"path": "app.py", "line": 6, "column": 6}),
                "dumps",
                true,
                None,
            ),
            // The Lua resolver cannot confirm that this name is external.
            (
                json!({"path": "app.lua", "line": 3, "column": 8}),
                "format",
                false,
                None,
            ),
        ] {
            for (tool, answer) in navigation_answers(&server, &question) {
                let matches = answer["matches"].as_array().expect("matches are a list");
                let lines = matches.iter().map(|one| one["line"].as_u64());
                let lines = lines.collect::<Option<Vec<_>>>();
                match (tool, &uses) {
                    ("find_references", Some((expected, _))) => {
                        assert_eq!(lines.as_ref(), Some(expected), "{question}");
                    }
                    ("incoming_calls", Some((_, expected))) => {
                        assert_eq!(matches.len(), *expected, "{question}");
                        assert!(matches.iter().all(|call| call["relation"] == "calls"));
                    }
                    _ => assert!(matches.is_empty(), "{tool} {question}: {matches:?}"),
                }
                let selection = &answer["target_selection"];
                assert_eq!(
                    selection["status"], "outside_repository",
                    "{tool} {question}"
                );
                assert_eq!(selection["symbol_query"], name, "{tool} {question}");
                assert_eq!(selection["candidate_count"], 0, "{tool} {question}");
                assert_eq!(
                    selection["same_rank_candidate_count"], 0,
                    "{tool} {question}"
                );
                assert!(
                    selection["selected_stable_symbol_id"].is_null(),
                    "{tool} {question}"
                );
                let is_complete = match tool {
                    "go_to_definition" | "find_declarations" => is_sure,
                    // The final `insert` has an unknown receiver, so coverage remains partial.
                    "find_references" | "incoming_calls" => uses.is_some() && name != "insert",
                    _ => false,
                };
                let mode = if is_complete {
                    "precise"
                } else {
                    "precise_partial"
                };
                assert_eq!(answer["mode"], mode, "{tool} {question}");
                assert_eq!(
                    answer["completeness"]["complete"], is_complete,
                    "{tool} {question}"
                );
                // Incomplete answers can report missing index coverage instead.
                if is_complete && matches.is_empty() {
                    assert_eq!(
                        answer["error_code"], "OUTSIDE_REPOSITORY",
                        "{tool} {question}"
                    );
                }
            }
        }

        for (question, file, line, mode) in [
            (rust(6, "insert"), "src/lib.rs", 3, "precise"),
            (
                json!({"symbol": "insert", "path": "src/lib.rs", "line": 8}),
                "src/lib.rs",
                3,
                "precise",
            ),
            (go(2, "Conn"), "wire.go", 2, "precise"),
            (go(4, "Printf"), "wire.go", 4, "precise"),
            (go(3, "Println"), "more/more.go", 2, "heuristic_no_precise"),
            (go(3, "lost"), "write.ts", 2, "heuristic_no_precise"),
        ] {
            let (_, definition) = navigation_answers(&server, &question).remove(0);
            assert_eq!(definition["matches"][0]["path"], file, "{question}");
            assert_eq!(definition["matches"][0]["line"], line, "{question}");
            assert_eq!(definition["mode"], mode, "{question}");
        }

        // External references must not appear as local symbol search results.
        let runtime = tokio::runtime::Runtime::new().expect("runtime should start");
        let found = SearchSymbolParams {
            query: "HashMap".to_owned(),
            ..Default::default()
        };
        let found = runtime.block_on(server.search_symbol(Parameters(found)));
        assert!(
            found
                .expect("there should be an answer")
                .0
                .matches
                .is_empty()
        );

        // The edit moves `Printf` to the stale index position of `Write`.
        let edited = GO_WITH_NAMES_FROM_OUTSIDE.replace("w.Write(1); ", "");
        fs::write(workspace_root.join("wire.go"), &edited).expect("failed to edit fixture");
        for (tool, answer) in navigation_answers(&server, &go(3, "Write")) {
            assert_eq!(answer["mode"], "heuristic_no_precise", "{tool}");
        }

        let _ = fs::remove_dir_all(workspace_root);
    });
}
