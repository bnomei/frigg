//! Goose navigation distinguishes resolved overloads from possible dispatch targets
//! when generic code leaves the receiver type open.

use super::*;

#[test]
fn goose_implicit_block_parameters_have_no_source_declaration_or_shared_references() {
    use crate::mcp::types::{NavigationTargetSelectionStatus, SearchTextParams};

    let path = "main.goose";
    let source = "struct Conn { fd: i64, inbuf: i64 }
fn release<F>(entry: Conn&) { F(entry); }
fn twice<F>() { F(); F(); }
fn visit(entry: Conn&) {
    var it = 7;
    release(entry) { print(it.inbuf); };
    release(entry) { print(it.inbuf); };
    twice() { print(it); };
    print(it);
}
";
    with_indexed_files(&[(path, source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let hits = runtime
            .block_on(server.search_text(Parameters(SearchTextParams {
                query: "it.inbuf".into(),
                ..Default::default()
            })))
            .expect("two blocks")
            .0
            .matches;
        assert_eq!(hits.len(), 2);
        let at = |line, name| GoToDefinitionParams {
            path: Some(path.into()),
            line: Some(line),
            column: Some(column_of(source, line, name)),
            ..Default::default()
        };
        let definition = |params| {
            runtime
                .block_on(server.go_to_definition(Parameters(params)))
                .expect("definition")
                .0
        };
        for hit in hits {
            let copied = GoToDefinitionParams {
                target: Some(hit.target_ref.expect("issued text target")),
                ..Default::default()
            };
            for params in [at(hit.line, "it.inbuf"), copied] {
                let answer = definition(params);
                assert!(answer.matches.is_empty());
                assert!(answer.completeness.complete);
                let selection = answer.target_selection.expect("implicit binding");
                assert_eq!(
                    selection.status,
                    NavigationTargetSelectionStatus::ImplicitParameter
                );
                assert!(selection.selected_stable_symbol_id.is_none());
                let recovery = answer.recovery;
                assert_eq!(recovery.error_code.as_deref(), Some("IMPLICIT_PARAMETER"));
                let message = recovery.message.expect("diagnostic");
                assert!(message.contains("implicit block parameter"));
            }
        }
        let references = runtime
            .block_on(server.find_references(Parameters(FindReferencesParams {
                path: Some(path.into()),
                line: Some(6),
                column: Some(column_of(source, 6, "it.inbuf")),
                ..Default::default()
            })))
            .expect("no shared binding across blocks")
            .0;
        assert!(references.matches.is_empty());
        assert!(!references.completeness.complete);
        for (line, name, declared) in [(6, "inbuf", 1), (8, "it", 5), (9, "it", 5)] {
            let answer = definition(at(line, name));
            assert_eq!(answer.matches.len(), 1);
            let found = &answer.matches[0];
            assert_eq!(
                (found.line, found.column),
                (declared, column_of(source, declared, name))
            );
        }
        let print = definition(at(6, "print"));
        assert_eq!(
            print.recovery.error_code.as_deref(),
            Some("OUTSIDE_REPOSITORY")
        );
    });
}

#[test]
fn goose_generators_and_literal_text_do_not_navigate_to_the_enclosing_function() {
    let source = "struct Item { value: bool }
fn fields() {}
fn main() {
    const for <N, A> in fields<Item> { print(N); }
    fields();
    print(\"fields\"); // fields
    let pure = 9.0;
    print(square_root(pure));
}
extern pure fn square_root(x: f64) -> f64 = \"sqrt\";
extern \"lib\" { pure fn sample() -> f64; }
";
    with_indexed_files(&[("main.goose", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let hits = runtime
            .block_on(
                server.search_text(Parameters(crate::mcp::types::SearchTextParams {
                    query: "fields".into(),
                    ..Default::default()
                })),
            )
            .expect("generator, ordinary function and non-code hits")
            .0
            .matches;
        assert_eq!(hits.len(), 5);
        for hit in hits.into_iter().filter(|hit| hit.line >= 4) {
            for query in [
                json!({"target": hit.target_ref}),
                json!({"path": hit.path, "line": hit.line, "column": hit.column}),
            ] {
                let answer = &navigation_answers(server, &query)[0].1;
                if hit.line != 5 {
                    assert_eq!(answer["matches"], json!([]));
                    assert_eq!(answer["completeness"]["complete"], false);
                } else {
                    assert_eq!(answer["matches"][0]["line"], 2);
                    assert_eq!(answer["mode"], "precise");
                }
            }
        }
        for (line, name) in [(10, "pure"), (10, "extern"), (11, "pure"), (8, "pure")] {
            let query = json!({"path": "main.goose", "line": line, "column": column_of(source, line, name)});
            let answer = &navigation_answers(server, &query)[0].1;
            if line == 8 {
                assert_eq!(answer["matches"][0]["line"], 7);
            } else {
                assert_eq!(answer["matches"], json!([]));
            }
        }
    });
}

#[test]
fn goose_file_module_target_survives_a_leading_comment() {
    let files = [
        ("main.goose", "import stats.score;\nfn main() {}\n"),
        ("stats/score.goose", "// Copyright\nfn rank() {}\n"),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let definition = |params| {
            runtime
                .block_on(server.go_to_definition(Parameters(params)))
                .expect("module definition")
                .0
                .matches
        };
        let found = definition(GoToDefinitionParams {
            path: Some("main.goose".into()),
            line: Some(1),
            column: Some(14),
            ..Default::default()
        });
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].path, "stats/score.goose");
        let target = found[0].target_ref.clone().expect("file module");
        let copied = definition(GoToDefinitionParams {
            target: Some(target.clone()),
            ..Default::default()
        });
        assert_eq!(copied.len(), 1);
        assert_eq!(copied[0].symbol, "score");
        assert_eq!(copied[0].path, found[0].path);
        assert_eq!(copied[0].stable_symbol_id, found[0].stable_symbol_id);
        let refs = runtime
            .block_on(server.find_references(Parameters(FindReferencesParams {
                target: Some(target),
                include_definition: Some(false),
                ..Default::default()
            })))
            .expect("module imports")
            .0
            .matches;
        assert_eq!(refs.len(), 1);
        assert_eq!(refs[0].path, "main.goose");
        assert_eq!(refs[0].column, column_of(files[0].1, 1, "stats.score"));
    });
}

#[test]
fn goose_file_module_is_not_the_namespace_on_its_first_line() {
    let files = [
        (
            "main.goose",
            "import util from \"./lib\";\nfn main() { util::run(); }\n",
        ),
        (
            "lib/util.goose",
            "namespace util;\nimport .util_ext;\nfn run() {}\n",
        ),
        ("lib/util_ext.goose", "namespace util;\nfn other() {}\n"),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let definition = |params| {
            runtime
                .block_on(server.go_to_definition(Parameters(params)))
                .expect("module definition")
                .0
                .matches
        };
        let first = definition(GoToDefinitionParams {
            path: Some("main.goose".into()),
            line: Some(1),
            column: Some(8),
            ..Default::default()
        });
        assert_eq!(first.len(), 1);
        let copied = definition(GoToDefinitionParams {
            target: first[0].target_ref.clone(),
            ..Default::default()
        });
        assert_eq!(copied.len(), 1);
        assert_eq!(copied[0].path, "lib/util.goose");
        assert_eq!(copied[0].column, 1);
        assert!(first[0].stable_symbol_id.is_some());
        assert_eq!(copied[0].stable_symbol_id, first[0].stable_symbol_id);
        let ns = definition(GoToDefinitionParams {
            path: Some("main.goose".into()),
            line: Some(2),
            column: Some(13),
            ..Default::default()
        });
        assert_eq!(ns.len(), 2);
        let id = ns[0].stable_symbol_id.as_ref().expect("shared namespace");
        assert_ne!(Some(id), first[0].stable_symbol_id.as_ref());
        for row in ns.iter() {
            let follow = definition(GoToDefinitionParams {
                target: row.target_ref.clone(),
                ..Default::default()
            });
            assert_eq!(follow.len(), 2);
            assert!(
                follow
                    .iter()
                    .all(|m| m.stable_symbol_id.as_ref() == Some(id))
            );
            let refs = runtime
                .block_on(server.find_references(Parameters(FindReferencesParams {
                    target: row.target_ref.clone(),
                    include_definition: Some(false),
                    ..Default::default()
                })))
                .expect("namespace use, not the import")
                .0
                .matches;
            assert_eq!(refs.len(), 1);
            assert_eq!((refs[0].path.as_str(), refs[0].line), ("main.goose", 2));
        }
    });
}

#[test]
fn goose_same_line_overloads_keep_their_signatures_and_callers() {
    let math = concat!(
        "extern pure fn sqrt(x: f64) -> f64 = \"gs_sqrt\";            ",
        "extern pure fn sqrt(x: f32) -> f32 = \"gs_sqrtf\";\n",
    );
    let main = "import stdlib.math;
fn main() {
    let x: f32 = 2.25;
    print(sqrt(16.0), \" \", sqrt(x));
}
";
    let files = [("stdlib/math.goose", math), ("main.goose", main)];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let path_regex = Some("^stdlib/math[.]goose$".to_owned());
        let symbols = runtime
            .block_on(server.search_symbol(Parameters(SearchSymbolParams {
                query: "sqrt".into(),
                path_regex: path_regex.clone(),
                ..Default::default()
            })))
            .expect("search overloads")
            .0
            .matches;
        assert_eq!(symbols.len(), 2);
        assert_ne!(symbols[0].stable_symbol_id, symbols[1].stable_symbol_id);
        let names = runtime
            .block_on(
                server.search_text(Parameters(crate::mcp::types::SearchTextParams {
                    query: "sqrt(".into(),
                    path_regex,
                    ..Default::default()
                })),
            )
            .expect("search declaration names")
            .0
            .matches;
        assert_eq!(names.len(), 2);
        let overloads = [(1, 16, 11, "f64"), (60, 75, 28, "f32")];
        for (index, (start, name, call, width)) in overloads.into_iter().enumerate() {
            let symbol = &symbols[index];
            assert_eq!(symbol.column, Some(start));
            assert_eq!(
                symbol.signature,
                Some(format!("sqrt(x: {width}) -> {width}"))
            );
            assert_eq!(names[index].column, name);
            let at = |path: &str, line, column| GoToDefinitionParams {
                path: Some(path.to_owned()),
                line: Some(line),
                column: Some(column),
                ..Default::default()
            };
            for params in [
                GoToDefinitionParams {
                    target: symbol.target_ref.clone(),
                    ..Default::default()
                },
                GoToDefinitionParams {
                    target: names[index].target_ref.clone(),
                    ..Default::default()
                },
                at("stdlib/math.goose", 1, name),
                at("main.goose", 4, call),
            ] {
                let answer = runtime
                    .block_on(server.go_to_definition(Parameters(params)))
                    .expect("follow overload")
                    .0;
                assert_eq!(answer.matches.len(), 1);
                let row = &answer.matches[0];
                assert_eq!(
                    (row.path.as_str(), row.line, row.column),
                    ("stdlib/math.goose", 1, name)
                );
                assert_eq!(row.precision.as_deref(), Some("precise"));
                assert_eq!(row.signature, symbol.signature);
                assert_eq!(row.stable_symbol_id, symbol.stable_symbol_id);
                let selection = answer.target_selection.expect("selected overload");
                assert_eq!(selection.selected_stable_symbol_id, symbol.stable_symbol_id);
            }
            let references = runtime
                .block_on(server.find_references(Parameters(FindReferencesParams {
                    target: symbol.target_ref.clone(),
                    include_definition: Some(false),
                    ..Default::default()
                })))
                .expect("follow overload to its caller")
                .0
                .matches;
            assert_eq!(references.len(), 1);
            let row = &references[0];
            assert_eq!(
                (row.path.as_str(), row.line, row.column),
                ("main.goose", 4, call)
            );
            assert_eq!(row.precision.as_deref(), Some("precise"));
            assert_eq!(row.signature, symbol.signature);
            assert_eq!(row.stable_symbol_id, symbol.stable_symbol_id);
        }
    });
}

#[test]
fn goose_protocol_calls_are_possible_uses_of_each_driver() {
    let files = [
        (
            "protocol.goose",
            "namespace protocol;
enum Op { Check }
fn run<S>(s: S&) { s.step(Op.Check); }
",
        ),
        (
            "a.goose",
            "namespace a;
import protocol;
struct A {}
fn step(s: A&, op: protocol::Op) {}
fn main() { var a = A {}; protocol::run(a); }
",
        ),
        (
            "b.goose",
            "namespace b;
import protocol;
struct B {}
fn step(s: B&, op: protocol::Op) {}
fn main() { var b = B {}; protocol::run(b); }
",
        ),
    ];
    with_indexed_files(&files, |server| {
        for path in ["a.goose", "b.goose"] {
            let query = json!({"path": path, "line": 4, "column": 4});
            for (tool, answer) in navigation_answers(server, &query) {
                if matches!(tool, "find_references" | "incoming_calls") {
                    assert!(
                        answer["matches"]
                            .as_array()
                            .expect("driver uses")
                            .iter()
                            .any(|row| row["path"] == "protocol.goose" && row["line"] == 3),
                        "{path} {tool}: {}",
                        answer["matches"]
                    );
                    assert_eq!(answer["completeness"]["complete"], false, "{path} {tool}");
                }
            }
        }
    });
}

#[test]
fn goose_forwarded_members_require_confirmation_even_with_one_known_owner() {
    let files = [
        (
            "api.goose",
            "namespace api;
fn run<T, F: fn(T&) -> bool>() -> bool { var s = T { .. }; F(s) }
fn read<T>(s: T&) -> bool { return s.ready && s.flush(); }
",
        ),
        (
            "main.goose",
            "import api;
struct Session { ready: bool = true }
struct Other { ready: bool = false }
fn main() { assert(api::run<Session>() { s => api::read(s) && s.ready }); }
fn flush(s: Session&) -> bool { true }
fn flush(s: Other&) -> bool { false }
",
        ),
    ];
    with_indexed_files(&files, |server| {
        for (column, definition) in [(39, 2), (49, 5)] {
            let generic = json!({"path":"api.goose", "line":3, "column":column});
            for (tool, answer) in navigation_answers(server, &generic) {
                assert_eq!(answer["matches"], json!([]), "{tool}: {answer}");
                let choices = &answer["target_selection"];
                assert_eq!(choices["candidate_count"], 1, "{tool}: {answer}");
                assert_eq!(
                    choices["candidates"][0]["line"], definition,
                    "{tool}: {answer}"
                );
                assert_eq!(
                    answer["completeness"]["complete"], false,
                    "{tool}: {answer}"
                );
            }
        }
        let field = json!({"path":"main.goose", "line":2, "column":18, "include_definition":false});
        let refs = &navigation_answers(server, &field)[2].1;
        assert_eq!(refs["mode"], "precise_partial");
        assert_eq!(refs["matches"][0]["path"], "api.goose");
        assert_eq!(refs["matches"][0]["precision"], "heuristic");
        assert_eq!(refs["matches"][1]["path"], "main.goose");
        assert_eq!(refs["matches"][1]["precision"], "precise");

        let read = json!({"path":"api.goose", "line":3, "column":4});
        let outgoing = &navigation_answers(server, &read)[5].1;
        let call = &outgoing["matches"][0];
        assert_eq!(call["precision"], "heuristic");
        let follow = json!({"target":call["target_ref"]});
        let definition = &navigation_answers(server, &follow)[0].1;
        assert_eq!(definition["matches"][0]["path"], "main.goose");
        assert_eq!(definition["matches"][0]["line"], 5);
    });
}

#[test]
fn goose_observer_specializations_are_possible_calls_not_definite_uses() {
    let source = r#"struct Pause {}
struct ResetCut {}
fn phase(p: Pause&, label: const u8[:], n: i64) {}
fn phase(c: ResetCut&, label: const u8[:], n: i64) {}
fn publish<S>(observer: S&, p: Pause&) {
    phase(p, "ok", 0); observer.phase("copy", 0);
}
fn main() { var p = Pause {}; var c = ResetCut {}; publish(c, p); }
"#;
    with_indexed_files(&[("main.goose", source)], |server| {
        let at = |line, column| {
            let query = json!({"path": "main.goose", "line": line, "column": column, "include_definition": false});
            navigation_answers(server, &query)
                .into_iter()
                .collect::<BTreeMap<_, _>>()
        };
        let forward = at(6, 33);
        assert_eq!(forward["go_to_definition"]["matches"], json!([]));
        assert_eq!(
            forward["go_to_definition"]["target_selection"]["candidate_count"],
            2
        );

        // Both calls share a line and caller. Keep their source order and distinct precision.
        let pause = at(3, 4);
        for (tool, column) in [
            ("find_references", "column"),
            ("incoming_calls", "call_column"),
        ] {
            assert_eq!(pause[tool]["mode"], "precise_partial", "{tool}");
            let rows = pause[tool]["matches"].as_array().expect("Pause uses");
            assert_eq!(rows.len(), 2, "{tool}: {rows:?}");
            assert_eq!(rows[0][column], 5);
            assert_eq!(rows[0]["precision"], "precise");
            assert_eq!(rows[1][column], 33);
            assert_eq!(rows[1]["precision"], "heuristic");
        }
        let publish = at(5, 4);
        let outgoing = &publish["outgoing_calls"];
        assert_eq!(outgoing["mode"], "precise_partial");
        let calls = outgoing["matches"].as_array().expect("publish calls");
        assert_eq!(calls.len(), 3);
        assert_eq!(calls[0]["precision"], "precise");
        assert!(calls[1..].iter().all(|row| row["precision"] == "heuristic"));
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        for row in &calls[1..] {
            let definition = runtime
                .block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                    target: serde_json::from_value(row["target_ref"].clone()).expect("callee"),
                    ..Default::default()
                })))
                .expect("follow outgoing call")
                .0;
            assert_eq!(definition.matches.len(), 1);
            assert_eq!(row["line"], definition.matches[0].line);
        }

        let target = pause["go_to_definition"]["matches"][0]["target_ref"].clone();
        let impact = runtime
            .block_on(server.impact_bundle(Parameters(ImpactBundleParams {
                target: serde_json::from_value(target).expect("Pause definition"),
                ..Default::default()
            })))
            .expect("impact")
            .0;
        assert!(!impact.completeness.complete);
        assert_eq!(impact.references[1].precision.as_deref(), Some("heuristic"));
        assert_eq!(
            impact.incoming_calls[1].precision.as_deref(),
            Some("heuristic")
        );
    });
}

#[test]
fn goose_callback_patterns_and_payloads_remain_possible_references() {
    let source = r#"enum Done { Ready { value: i64 } }
fn poll() -> Done { Done.Ready { 1 } }
fn drive<F>() {
    match F() { Ready p => print(p.value) }
}
fn main() { drive(poll); }
"#;
    with_indexed_files(&[("main.goose", source)], |server| {
        for word in ["Ready", "value"] {
            let at = |line| {
                navigation_answers(
                    server,
                    &json!({
                        "path":"main.goose", "line":line, "column":column_of(source, line, word),
                        "include_definition":false
                    }),
                )
            };
            let forward = at(4);
            let definition = &forward[0].1;
            assert_eq!(definition["matches"], json!([]));
            assert_eq!(definition["target_selection"]["candidate_count"], 1);
            let reverse = at(1);
            let uses = &reverse[2].1;
            assert_eq!(uses["completeness"]["complete"], false);
            let sites = uses["matches"].as_array().expect("references");
            assert!(
                sites
                    .iter()
                    .any(|site| site["line"] == 4 && site["precision"] == "heuristic")
            );
            if word == "Ready" {
                assert!(
                    sites
                        .iter()
                        .any(|site| site["line"] == 2 && site["precision"] == "precise")
                );
            }
        }
    });
}

#[test]
fn goose_calls_with_type_arguments_link_only_the_invoked_name() {
    let source = "namespace math;
fn pick<T>(item: T) -> T { return item; }
fn demo(n: i32) {
    let callback = pick;
    let first = pick<i32>(n);
    let second = math::pick<i32>(n);
}
";
    with_indexed_files(&[("math.goose", source)], |server| {
        for (line, direction) in [(2, "incoming_calls"), (3, "outgoing_calls")] {
            let query = json!({"path":"math.goose", "line":line, "column":4});
            let answers: BTreeMap<_, _> = navigation_answers(server, &query).into_iter().collect();
            let calls = answers[direction]["matches"]
                .as_array()
                .expect("call sites");
            let sites: Vec<_> = calls
                .iter()
                .map(|row| (&row["call_line"], &row["call_column"]))
                .collect();
            assert_eq!(sites, [(&json!(5), &json!(17)), (&json!(6), &json!(24))]);
        }
    });
}

#[test]
fn generic_goose_arguments_keep_only_compatible_overloads() {
    let source = "struct Box<T> { value: T }
fn size(box: Box<bool>) -> u32 { return 1; }
fn size(box: Box<i32>) -> u32 { return size(box, 0); }
fn size(box: Box<i32>, pad: u32) -> u32 { return 4 + pad; }
fn measure<T>(item: Box<T>) -> u32 { return size(item); }
";
    with_indexed_files(&[("main.goose", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let hit = runtime
            .block_on(
                server.search_text(Parameters(crate::mcp::types::SearchTextParams {
                    query: "size(item)".into(),
                    ..Default::default()
                })),
            )
            .expect("generic call")
            .0
            .matches
            .remove(0);
        for query in [
            json!({"target": hit.target_ref}),
            json!({"path": hit.path, "line": hit.line, "column": hit.column}),
        ] {
            for (tool, answer) in navigation_answers(server, &query) {
                assert_eq!(answer["matches"], json!([]), "{tool}");
                let selection = &answer["target_selection"];
                assert_eq!(selection["candidate_count"], 2, "{tool}: {selection}");
                assert_eq!(selection["candidates"][0]["line"], 2, "{tool}");
                assert_eq!(selection["candidates"][1]["line"], 3, "{tool}");
                if tool == "go_to_definition" {
                    let actions = answer["next_actions"].as_array().expect("overload choices");
                    assert_eq!(actions.len(), 2);
                    for (action, line) in actions.iter().zip([2, 3]) {
                        let args = serde_json::from_value(action["arguments"].clone())
                            .expect("overload definition arguments");
                        let retry = runtime
                            .block_on(server.go_to_definition(Parameters(args)))
                            .expect("navigate to suggested overload")
                            .0;
                        assert_eq!(retry.matches.len(), 1, "{action}");
                        assert_eq!(retry.matches[0].line, line);
                    }
                }
            }
        }
    });
}
