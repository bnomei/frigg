//! Blood navigation distinguishes bindings from literal text and uses reference targets
//! to tell a field from a local at the same shorthand position.

use super::*;

#[test]
fn shorthand_reference_targets_preserve_the_selected_declaration() {
    let source = "struct Globals {\n    durable: bool\n}\nfn config() -> Globals {\n    let durable = true\n    Globals { durable }\n}\n";
    with_indexed_files(&[("main.blood", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime should start");
        for line in [2, 5] {
            let params = FindReferencesParams {
                path: Some("main.blood".to_owned()),
                line: Some(line),
                column: Some(column_of(source, line, "durable")),
                include_definition: Some(false),
                ..Default::default()
            };
            let references = runtime
                .block_on(server.find_references(Parameters(params)))
                .expect("references")
                .0;
            assert_eq!(references.matches.len(), 1);
            let shared = &references.matches[0];
            assert_eq!((shared.line, shared.column), (6, 15));
            let params = GoToDefinitionParams {
                target: shared.target_ref.clone(),
                ..Default::default()
            };
            let definition = runtime
                .block_on(server.go_to_definition(Parameters(params)))
                .expect("follow shorthand")
                .0;
            assert_eq!(definition.matches.len(), 1);
            assert_eq!(definition.matches[0].line, line);
            let impact = runtime
                .block_on(server.impact_bundle(Parameters(ImpactBundleParams {
                    target: definition.matches[0].target_ref.clone(),
                    ..Default::default()
                })))
                .expect("inspect the selected declaration")
                .0;
            assert_eq!(impact.symbols.len(), 1);
            assert_eq!(
                impact.symbols[0].kind,
                if line == 2 { "field" } else { "variable" }
            );
        }
    });
}

#[test]
fn blood_native_search_follows_only_explicit_service_aliases_on_the_page() {
    let source = r#"namespace demo;
pub fn copy() {}
pub extern service Sys {
    fn copy() -> i32 = "native_copy";
}
pub service Fake { fn text() -> str = "not_native"; }
"#;
    with_indexed_files(
        &[
            ("src/api.blood", source),
            (
                "native/io.c",
                "int native_copy(void);\nint native_copy_alt(void);\n",
            ),
        ],
        |server| {
            let runtime = tokio::runtime::Runtime::new().expect("runtime");
            let search =
                |query: &str, limit| {
                    let result = runtime
                        .block_on(server.search_symbol(Parameters(SearchSymbolParams {
                            query: query.to_owned(),
                            limit,
                            path_regex: Some("^src/".to_owned()),
                            ..Default::default()
                        })))
                        .expect("search")
                        .0;
                    assert!(!result.matches.is_empty());
                    result.recovery.next_actions.into_iter().find_map(|action| {
                        match action.target {
                            crate::mcp::types::NextActionTarget::SearchText(params) => Some(params),
                            _ => None,
                        }
                    })
                };
            for query in ["copy", "Sys.copy", "demo.Sys.copy"] {
                let params = search(query, None).expect("native follow-up");
                assert_eq!(
                    params.repository_id,
                    Some(server.known_workspaces().remove(0).repository_id)
                );
                let hits = runtime
                    .block_on(server.search_text(Parameters(params)))
                    .expect("replay")
                    .0
                    .matches;
                assert_eq!(hits.len(), 2);
                assert!(
                    hits.iter()
                        .any(|hit| hit.path == "native/io.c" && hit.line == 1)
                );
            }
            assert!(search("copy", Some(1)).is_none());
            assert!(search("Sys.cop", None).is_none());
            assert!(search("Fake.text", None).is_none());
        },
    );
}

#[test]
fn blood_variant_patterns_are_references_but_only_constructors_are_calls() {
    let source = r#"namespace demo
enum Color { Index(u8), Other }
fn map(c: Color) -> Color {
    match c {
        .Index(i) if i > 0 => .Index(i)
        _ => Color.Index(0)
    }
}
fn indexed(c: Color) -> bool { c is .Index(_) }
"#;
    with_indexed_files(&[("colors.blood", source)], |server| {
        let query =
            json!({"path":"colors.blood", "line":2, "column":14, "include_definition":false});
        let answers = navigation_answers(server, &query);
        let refs = answers[2].1["matches"].as_array().expect("variant uses");
        assert_eq!(refs.len(), 4, "{refs:?}");
        let caller = json!({"path":"colors.blood", "line":3, "column":4});
        let outgoing = navigation_answers(server, &caller);
        for answer in [&answers[4].1, &outgoing[5].1] {
            let calls = answer["matches"].as_array().expect("constructor calls");
            let sites = calls
                .iter()
                .map(|row| (&row["call_line"], &row["call_column"]))
                .collect::<Vec<_>>();
            assert_eq!(sites, [(&json!(5), &json!(32)), (&json!(6), &json!(20))]);
        }
    });
}

#[test]
fn blood_test_titles_own_their_outgoing_calls() {
    let source = r#"namespace demo
fn check() {}
test "check twice" {
    check()
    check()
}
prop "check once" { check() }
"#;
    with_indexed_files(&[("demo_tests.blood", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let incoming = runtime
            .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                symbol: Some("check".into()),
                ..Default::default()
            })))
            .expect("check callers")
            .0;
        assert_eq!(incoming.matches.len(), 3);
        for (line, sites) in [(3, &[4, 5][..]), (7, &[7][..])] {
            let caller = incoming
                .matches
                .iter()
                .find(|m| m.line == line)
                .expect("test");
            let outgoing = runtime
                .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                    target: caller.target_ref.clone(),
                    ..Default::default()
                })))
                .expect("calls from the test")
                .0;
            assert_eq!(outgoing.mode, NavigationMode::Precise);
            let calls: Vec<_> = outgoing
                .matches
                .iter()
                .filter_map(|m| m.call_line)
                .collect();
            assert_eq!(calls, sites);
        }
    });
}

#[test]
fn blood_exports_offer_native_text_evidence_without_inventing_call_edges() {
    let source = "namespace api\n@export(\"ffi_read\")\npub fn read() {}\npub fn libs() {}\n";
    with_indexed_files(
        &[
            ("api.blood", source),
            ("package.blood", "Package { libs: [] }\n"),
            ("tests/read.c", "void check(void) { ffi_read(); }\n"),
        ],
        |server| {
            for line in [3, 4] {
                let question = json!({"path":"api.blood", "line":line, "column":8});
                for (tool, answer) in navigation_answers(server, &question) {
                    if tool == "incoming_calls" {
                        assert_eq!(answer["matches"], json!([]));
                        assert_eq!(
                            answer["next_actions"][0]["arguments"]["query"] == "ffi_read",
                            line == 3,
                            "{answer}"
                        );
                    }
                }
            }
            let question = json!({"path":"package.blood", "line":1, "column":11});
            for (tool, answer) in navigation_answers(server, &question) {
                if matches!(tool, "go_to_definition" | "find_references") {
                    assert_eq!(answer["matches"], json!([]), "{tool}");
                    assert_eq!(answer["target_selection"]["symbol_query"], "libs");
                }
            }
        },
    );
}

#[test]
fn blood_attribute_keys_never_select_the_enum_or_a_previous_variant() {
    use crate::mcp::types::{NavigationTargetSelectionStatus, SearchTextParams};

    let derive = "namespace blood;
pub struct TokenAttrs { pub spell: str }
@deriver(blood.derive_tokens, attrs: blood.TokenAttrs)
pub trait Tokens { }
pub fn derive_tokens() { }
pub trait Extras { }
";
    let kinds = r#"namespace blood;
@derive(blood.Tokens)
pub enum ContextWord {
    @blood.Tokens(spell: "in") In
    @blood.Tokens(spell: "where") Where
    @blood.Extras(spell: "from") From
}
fn previous() -> ContextWord { ContextWord.In }
"#;
    let files = [("derive.blood", derive), ("kinds.blood", kinds)];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let search = SearchTextParams {
            query: "spell".to_owned(),
            ..Default::default()
        };
        let hits = runtime
            .block_on(server.search_text(Parameters(search)))
            .expect("search for the attribute keys")
            .0
            .matches;
        for line in [5, 6] {
            let hit = hits
                .iter()
                .find(|hit| hit.path == "kinds.blood" && (hit.line, hit.column) == (line, 19))
                .expect("key in the variant attribute");
            let direct = FindReferencesParams {
                path: Some(hit.path.clone()),
                line: Some(line),
                column: Some(19),
                include_definition: Some(true),
                ..Default::default()
            };
            let replay = FindReferencesParams {
                target: hit.target_ref.clone(),
                include_definition: Some(true),
                ..Default::default()
            };
            for params in [direct, replay] {
                let answer = runtime
                    .block_on(server.find_references(Parameters(params)))
                    .expect("follow the attribute key")
                    .0;
                if line == 5 {
                    let places = answer
                        .matches
                        .iter()
                        .map(|row| (row.path.as_str(), row.line, row.column));
                    assert_eq!(
                        places.collect::<Vec<_>>(),
                        [
                            ("derive.blood", 2, 29),
                            ("kinds.blood", 4, 19),
                            ("kinds.blood", 5, 19),
                        ]
                    );
                } else {
                    assert!(answer.matches.is_empty());
                    let selection = answer.target_selection.expect("no schema for Extras");
                    assert_eq!(
                        selection.status,
                        NavigationTargetSelectionStatus::Unresolved
                    );
                    assert_eq!(selection.symbol_query, "spell");
                }
            }
        }
    });
}

#[test]
fn blood_unresolved_chained_members_do_not_select_the_caller() {
    use crate::mcp::types::{NavigationTargetSelectionStatus, SearchTextParams};

    let source = "fn span(v: simd<u8, 32>) -> u32 {
    let four = std.simd.u8x32.splat(0xF0)
    ((v & four) == four).bitmask().popcount() + (v == v).bitmask().popcount()
}
fn caller(v: simd<u8, 32>) -> u32 { span(v) }
enum Draw { Picture(u32), Empty }
fn draw() -> Draw { .Picture(1) }
";
    with_indexed_files(&[("main.blood", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        for (query, expected) in [(".Picture(", vec![6]), (".popcount(", vec![])] {
            let result = runtime
                .block_on(server.search_text(Parameters(SearchTextParams {
                    query: query.to_owned(),
                    ..Default::default()
                })))
                .expect("search from the dot")
                .0;
            assert!(!result.matches.is_empty());
            for hit in result.matches {
                let definitions = runtime
                    .block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                        target: hit.target_ref,
                        ..Default::default()
                    })))
                    .expect("follow the member, not its enclosing function")
                    .0;
                assert_eq!(
                    definitions
                        .matches
                        .iter()
                        .map(|m| m.line)
                        .collect::<Vec<_>>(),
                    expected
                );
            }
        }
        for (name, columns) in [("popcount", [36, 68]), ("four", [11, 20])] {
            let hits = runtime
                .block_on(server.search_text(Parameters(SearchTextParams {
                    query: name.to_owned(),
                    ..Default::default()
                })))
                .expect("find both occurrences")
                .0
                .matches;
            for column in columns {
                let target = hits
                    .iter()
                    .find(|hit| (hit.line, hit.column) == (3, column))
                    .and_then(|hit| hit.target_ref.as_ref())
                    .expect("target for this occurrence");
                let direct = json!({"path": "main.blood", "line": 3, "column": column});
                let mut named = direct.clone();
                named["symbol"] = json!(name);
                for question in [json!({"target": target}), direct, named] {
                    let params = serde_json::from_value(question.clone()).expect("definition");
                    let definition = runtime
                        .block_on(server.go_to_definition(Parameters(params)))
                        .expect("resolve the exact token")
                        .0;
                    if name == "four" {
                        assert_eq!(definition.mode, NavigationMode::Precise);
                        assert_eq!(definition.matches.len(), 1);
                        let row = &definition.matches[0];
                        assert_eq!((row.line, row.column), (2, 9));
                        continue;
                    }
                    let params = serde_json::from_value(question).expect("references");
                    let references = runtime
                        .block_on(server.find_references(Parameters(params)))
                        .expect("do not return calls to span")
                        .0;
                    assert!(definition.matches.is_empty());
                    assert!(references.matches.is_empty());
                    for selection in [definition.target_selection, references.target_selection] {
                        let selection = selection.expect("unresolved member");
                        assert_eq!(
                            selection.status,
                            NavigationTargetSelectionStatus::Unresolved
                        );
                        assert_eq!(selection.symbol_query, name);
                    }
                }
            }
        }
    });
}

#[test]
fn blood_let_shorthand_search_targets_distinguish_the_field_and_each_local() {
    let source = r#"struct Handle { parent_fd: str, leaf: str }
fn close(move fd: str) {}
fn finish(first: Handle, second: Option<Handle>) {
    if first.parent_fd == "" { return }
    let .Some(h) = second else {
        let Handle { parent_fd, .. } = first
        close(move parent_fd)
        return
    }
    let Handle { parent_fd, leaf } = h
    defer close(move parent_fd)
    if parent_fd == leaf { return }
    let _ = parent_fd.len()
}
"#;
    with_indexed_files(&[("main.blood", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let hit = runtime
            .block_on(
                server.search_text(Parameters(crate::mcp::types::SearchTextParams {
                    query: " parent_fd.len()".into(),
                    ..Default::default()
                })),
            )
            .expect("match with leading whitespace")
            .0
            .matches
            .remove(0);
        let local = runtime
            .block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                target: hit.target_ref,
                ..Default::default()
            })))
            .expect("binding, not enclosing function")
            .0;
        assert_eq!(local.matches[0].line, 10);
        let search = crate::mcp::types::SearchTextParams {
            query: "parent_fd".to_owned(),
            ..Default::default()
        };
        let hits = runtime
            .block_on(server.search_text(Parameters(search)))
            .expect("find field and bindings")
            .0
            .matches;
        // A search hit on either shorthand selects the field, not the local it defines.
        for (declared, uses) in [
            ((1, 17), &[(4, 14), (6, 22), (10, 18)][..]),
            ((6, 22), &[(7, 20)][..]),
            ((10, 18), &[(11, 22), (12, 8), (13, 13)][..]),
        ] {
            for &site in uses {
                let hit = hits
                    .iter()
                    .find(|hit| (hit.line, hit.column) == site)
                    .expect("text hit");
                let definition = runtime
                    .block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                        target: hit.target_ref.clone(),
                        ..Default::default()
                    })))
                    .expect("follow the search target")
                    .0;
                assert_eq!(definition.mode, NavigationMode::Precise, "{site:?}");
                assert_eq!(definition.matches.len(), 1, "{site:?}");
                let row = &definition.matches[0];
                assert_eq!((row.line, row.column), declared, "{site:?}");
                let references = runtime
                    .block_on(server.find_references(Parameters(FindReferencesParams {
                        target: row.target_ref.clone(),
                        include_definition: Some(false),
                        ..Default::default()
                    })))
                    .expect("follow the selected definition")
                    .0;
                let places = references.matches.iter().map(|row| (row.line, row.column));
                assert_eq!(places.collect::<Vec<_>>(), uses, "{site:?}");
            }
        }
    });
}

#[test]
fn blood_nested_match_shorthand_keeps_the_local_and_field_separate() {
    let source = r#"struct Error { que: str }
fn importa(move item: Result<u64, Error>) fails { Error } {
    match move item {
        .Ok(_) => {}
        .Err(Error { que }) => {
            let motivo = "$que"
            fail Error { que: motivo }
        }
    }
}
"#;
    with_indexed_files(&[("main.blood", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        for (line, declared, uses) in [
            (6, (5, 22), &[(6, 28)][..]),
            (7, (1, 16), &[(5, 22), (7, 26)][..]),
        ] {
            let definition = runtime
                .block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                    path: Some("main.blood".to_owned()),
                    line: Some(line),
                    column: Some(column_of(source, line, "que")),
                    ..Default::default()
                })))
                .expect("resolve interpolation or field label")
                .0;
            assert_eq!(definition.mode, NavigationMode::Precise);
            assert_eq!(definition.matches.len(), 1);
            let row = &definition.matches[0];
            assert_eq!((row.line, row.column), declared);
            let references = runtime
                .block_on(server.find_references(Parameters(FindReferencesParams {
                    target: row.target_ref.clone(),
                    include_definition: Some(false),
                    ..Default::default()
                })))
                .expect("follow the selected definition")
                .0;
            let places = references.matches.iter().map(|row| (row.line, row.column));
            assert_eq!(places.collect::<Vec<_>>(), uses);
        }
    });
}

#[test]
fn blood_escaped_quotes_and_delimiters_do_not_select_the_enclosing_function() {
    use crate::mcp::types::{NavigationTargetSelectionStatus, SearchTextParams};

    let source = r#"pub fn with_source(out: str, source: str) {
    out.push("\"source\":\"")
    out.push(source)
    out.push("\"}")
}
fn send(s: str) { with_source(s, s) }
fn ready(a: bool, b: bool) -> bool { a || b }
fn check() { try { send("ok")? } catch { Error { .. } => return } }
fn execute(s: str) needs { Console } fails { Error } { send(s) }
struct Pull { id: i32 }
fn load(data: str) { decode<Vec<Pull>>(data) }
fn tenths(v: i32, unit: str) -> str { "${v/10}.${v%10} $v° $v$unit" }
fn unpack() { let (_,_,next) = bounds(); use_next(next) }
fn pick(value: i32) -> i32 { match value { _ => value } }
fn banner(n: i32) -> str { "█▀▀▄\n" }
"#;
    with_indexed_files(&[("main.blood", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let hits = |query: &str| {
            runtime
                .block_on(server.search_text(Parameters(SearchTextParams {
                    query: query.into(),
                    ..Default::default()
                })))
                .expect("find delimiter")
                .0
                .matches
        };
        let mut tokens = hits("\"");
        assert_eq!(tokens.len(), 14);
        tokens.extend(hits("i32").into_iter().filter(|hit| hit.line == 12));
        tokens.extend(hits("str").into_iter().filter(|hit| hit.line == 12));
        for query in [
            "█▀▀▄",
            "|| b",
            "?",
            "..",
            "needs",
            "fails",
            "->",
            "> bool",
            "/10",
            "%10",
            "°",
            "(_,_,next)",
            "= bounds",
            ") = bounds",
            ", s)",
            ") }",
        ] {
            tokens.push(hits(query).remove(0));
        }
        for angle in ["<", ">"] {
            let brackets = hits(angle).into_iter().filter(|hit| hit.line == 11);
            let start = tokens.len();
            tokens.extend(brackets);
            assert_eq!(tokens.len() - start, 2);
        }
        let cursor = |line, column| GoToDefinitionParams {
            path: Some("main.blood".into()),
            line: Some(line),
            column: Some(column),
            ..Default::default()
        };
        let definition = |params| {
            runtime
                .block_on(server.go_to_definition(Parameters(params)))
                .expect("resolve the selected byte")
                .0
        };
        tokens.extend(hits("=>").into_iter().filter(|hit| hit.line == 14));
        let arm = hits("=> value").remove(0);
        let selected = definition(GoToDefinitionParams {
            target: arm.target_ref,
            ..Default::default()
        });
        assert_eq!(selected.matches[0].column, column_of(source, 14, "value:"));
        for hit in tokens {
            let target = hit.target_ref.expect("token target");
            for params in [
                cursor(hit.line, hit.column),
                GoToDefinitionParams {
                    target: Some(target.clone()),
                    ..Default::default()
                },
            ] {
                let answer = definition(params);
                assert!(answer.matches.is_empty(), "{}:{}", hit.line, hit.column);
                assert_eq!(
                    answer.target_selection.expect("token").status,
                    NavigationTargetSelectionStatus::Unresolved
                );
            }
            let impact = runtime
                .block_on(server.impact_bundle(Parameters(ImpactBundleParams {
                    target: Some(target),
                    ..Default::default()
                })))
                .expect("token has no callers")
                .0;
            assert!(impact.incoming_calls.is_empty());
            assert_eq!(
                impact.target_selection.expect("token").status,
                NavigationTargetSelectionStatus::Unresolved
            );
        }
        for (line, column, declaration) in [
            (3, 14, (1, 30)),
            (6, 19, (1, 8)),
            (11, 36, (10, 8)),
            (12, column_of(source, 12, "v/"), (12, 11)),
            (12, column_of(source, 12, "v%"), (12, 11)),
            (12, column_of(source, 12, "$v"), (12, 11)),
            (12, column_of(source, 12, "v°"), (12, 11)),
            (12, column_of(source, 12, "$unit"), (12, 19)),
            (
                13,
                column_of(source, 13, "next) }"),
                (13, column_of(source, 13, "next")),
            ),
        ] {
            let answer = definition(cursor(line, column));
            assert_eq!(answer.mode, NavigationMode::Precise);
            assert_eq!(
                (answer.matches[0].line, answer.matches[0].column),
                declaration
            );
        }
    });
}

#[test]
fn blood_catch_navigation_separates_shorthand_literal_and_interpolation() {
    use crate::mcp::types::{NavigationTargetSelectionStatus, SearchTextParams};

    let source = r#"namespace motor
struct Error { codigo: i32 }
fn atiende() -> str {
    try { fail Error { codigo: 1 } } catch {
        Error { codigo } => "{\"codigo\":$codigo,\"atiende\":true,\"ms\":\"${codigo}ms\"}"
    }
}
fn etiqueta() -> str { return "atiende" }
fn option() -> str { return "--atiende" }
fn limit(ch: u8) -> bool { return ch == '\\' || ch == 64 }
fn report() {
    // codigo appears in an error
    /// atiende reports errors
    if ready() { atiende() } else { return }
    for item in move items { consume(move item) }
}
fn retry() { send() catch { net.Error { kind: .UnknownCa, .. } => return } }
@budget(max_steps: 60000000)
fn unpack() { for _ in 0..3 { let _ = retry() } }
fn anchor(s: str) -> str { if s.ends_with("$") { return s }; "${s}$$" }
fn split(s: str) { s.find("?!") }
fn render(s: str) -> str { "${s.len()},${s}" }
fn percent(n: i32) -> str { "${n}%" }
"#;
    with_indexed_files(&[("main.blood", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let hits = runtime
            .block_on(server.search_text(Parameters(SearchTextParams {
                query: "codigo".to_owned(),
                ..Default::default()
            })))
            .expect("search for all three spellings in the catch arm")
            .0
            .matches;
        let cursor = |column| GoToDefinitionParams {
            path: Some("main.blood".to_owned()),
            line: Some(5),
            column: Some(column),
            ..Default::default()
        };
        let definition = |params| {
            runtime
                .block_on(server.go_to_definition(Parameters(params)))
                .expect("resolve catch arm")
                .0
        };
        // The shorthand refers to the field and defines the local used by `$codigo`.
        for (column, expected) in [(17, Some((2, 16))), (33, None), (43, Some((5, 17)))] {
            let target = hits
                .iter()
                .find(|hit| hit.line == 5 && hit.column == column)
                .and_then(|hit| hit.target_ref.clone())
                .expect("target at this occurrence");
            let follow = GoToDefinitionParams {
                target: Some(target),
                ..Default::default()
            };
            for params in [follow, cursor(column)] {
                let answer = definition(params);
                let places = answer.matches.iter().map(|row| (row.line, row.column));
                assert_eq!(places.collect::<Vec<_>>(), expected.as_slice(), "{column}");
                if expected.is_some() {
                    assert_eq!(answer.mode, NavigationMode::Precise);
                } else {
                    let selection = answer.target_selection.expect("unresolved key");
                    assert_eq!(
                        selection.status,
                        NavigationTargetSelectionStatus::Unresolved
                    );
                    assert_eq!(selection.symbol_query, "codigo");
                    assert_eq!(answer.mode, NavigationMode::HeuristicNoPrecise);
                }
            }
        }
        // Even a key matching a declared name is data. Punctuation can still select the body.
        let key = definition(cursor(column_of(source, 5, "atiende")));
        assert!(key.matches.is_empty());
        for (query, spelling) in [
            ("\"atiende\"", "atiende"),
            ("--atiende", "atiende"),
            ("64", "64"),
            (r"\\", r"'\\'"),
            ("codigo appears", "codigo"),
            ("atiende reports", "atiende"),
            ("else", "else"),
            ("return }", "return"),
            ("move items", "move"),
            ("move item)", "move"),
            ("UnknownCa", "UnknownCa"),
            ("@budget", "budget"),
            ("budget", "budget"),
            ("_ in", "_"),
            ("_ =", "_"),
            ("\"$\"", "$"),
            ("$$", "$$"),
            ("\"?!\"", "?!"),
            ("?!", "?!"),
            ("%", "%"),
            ("},${s}", "}"),
            ("{ atiende()", "{"),
            ("} else {", "}"),
        ] {
            let quoted = runtime
                .block_on(server.search_text(Parameters(SearchTextParams {
                    query: query.into(),
                    ..Default::default()
                })))
                .expect("quoted literal")
                .0
                .matches
                .remove(0);
            for params in [
                GoToDefinitionParams {
                    target: quoted.target_ref,
                    ..Default::default()
                },
                GoToDefinitionParams {
                    line: Some(quoted.line),
                    ..cursor(quoted.column)
                },
            ] {
                let literal = definition(params);
                assert!(literal.matches.is_empty(), "{query}");
                let selection = literal.target_selection.expect("literal");
                assert_eq!(selection.symbol_query, spelling);
            }
        }
        let colon = definition(cursor(column_of(source, 5, ":$codigo")));
        assert_eq!(colon.matches[0].symbol, "atiende");
        let end = definition(GoToDefinitionParams {
            line: Some(22),
            ..cursor(column_of(source, 22, "}\""))
        });
        assert_eq!((end.matches[0].line, end.matches[0].column), (22, 11));
        for query in ["$codigo", "${codigo}ms"] {
            let interpolation = runtime
                .block_on(server.search_text(Parameters(SearchTextParams {
                    query: query.into(),
                    ..Default::default()
                })))
                .expect("search including interpolation marker")
                .0
                .matches
                .remove(0);
            assert_eq!(interpolation.column, column_of(source, 5, query));
            for params in [
                cursor(interpolation.column),
                GoToDefinitionParams {
                    target: interpolation.target_ref,
                    ..Default::default()
                },
            ] {
                let binding = definition(params);
                assert_eq!(
                    (binding.matches[0].line, binding.matches[0].column),
                    (5, 17)
                );
            }
        }
    });
}
