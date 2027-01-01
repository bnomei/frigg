//! Rust navigation with the built-in resolver, including partial coverage under
//! `cfg(test)` and retry hints while a replacement index is being written.

use super::*;

#[test]
fn rust_test_build_limits_definition_and_declaration_coverage() {
    let source = r#"mod other;
pub struct Conf;
impl Conf {
    #[cfg(not(test))]
    pub fn store(&self) {}
    pub fn load(&self) {}
}
struct Other; impl Other { fn check(&self) {} }
fn run(c: Conf) { c.store(); c.load(); }
#[cfg(test)]
mod tests {
    use super::Conf;
    impl Conf {
        pub fn store(&self) {}
        pub fn check(&self) {}
    }
    fn save(c: Conf) { c.store(); c.check(); }
}
"#;
    let files = [
        ("Cargo.toml", "[package]\nname = \"demo\"\n"),
        ("src/lib.rs", source),
        (
            "src/other.rs",
            "struct Conf; impl Conf { fn check(&self) {} }",
        ),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let search = crate::mcp::types::SearchTextParams {
            query: "store".to_owned(),
            ..Default::default()
        };
        let hits = runtime
            .block_on(server.search_text(Parameters(search)))
            .expect("store")
            .0
            .matches;
        let hit = hits
            .into_iter()
            .find(|hit| hit.line == 9)
            .expect("runtime call");
        let cursor = |line, name| {
            json!({
                "path": "src/lib.rs", "line": line, "column": column_of(source, line, name),
            })
        };
        for mut request in [
            cursor(9, "store"),
            json!({"target": hit.target_ref.expect("text target")}),
        ] {
            for mode in ["compact", "full"] {
                request["response_mode"] = json!(mode);
                let definition =
                    serde_json::from_value(request.clone()).expect("definition params");
                let declaration =
                    serde_json::from_value(request.clone()).expect("declaration params");
                let def = runtime
                    .block_on(server.go_to_definition(Parameters(definition)))
                    .expect("definition");
                let decl = runtime
                    .block_on(server.find_declarations(Parameters(declaration)))
                    .expect("declaration");
                for answer in [json!(def.0), json!(decl.0)] {
                    assert_eq!(answer["matches"].as_array().expect("rows").len(), 1);
                    assert_eq!(answer["matches"][0]["line"], 14);
                    assert_eq!(answer["matches"][0]["precision"], "precise_partial");
                    assert_eq!(answer["mode"], "precise_partial");
                    assert_eq!(answer["completeness"]["complete"], false);
                    assert_eq!(
                        answer["completeness"]["incomplete_reasons"],
                        json!(["navigation_partial_coverage"])
                    );
                    let hint = answer["correction_hint"].as_str().expect("build caveat");
                    assert!(hint.contains("cfg(test)") && hint.contains("src/lib.rs:5"));
                    let action = &answer["next_actions"][0];
                    assert_eq!(action["tool"], "search_symbol");
                    assert_eq!(action["arguments"]["query"], "store");
                    assert_eq!(action["arguments"]["path_class"], "runtime");
                    assert_eq!(action["arguments"]["path_regex"], r"^src/lib\.rs$");
                    if mode == "full" {
                        let metadata = &answer["metadata"];
                        assert_eq!(metadata["precision"], answer["mode"]);
                        assert_eq!(metadata["precise"]["rust_cfg"]["test"], true);
                        assert_eq!(answer["note"], metadata.to_string());
                    } else {
                        assert!(answer.get("metadata").is_none());
                    }
                }
            }
        }
        // Test callers still select the test impl. Namesakes on another type or path don't count.
        for (line, name, selected, complete) in [
            (17, "store", 14, false),
            (17, "check", 15, true),
            (9, "load", 6, true),
        ] {
            let params = serde_json::from_value(cursor(line, name)).expect("cursor params");
            let answer = runtime
                .block_on(server.go_to_definition(Parameters(params)))
                .expect("definition")
                .0;
            assert_eq!(answer.matches[0].line, selected);
            assert_eq!(answer.completeness.complete, complete);
            assert_eq!(answer.recovery.correction_hint.is_none(), complete);
        }
    });
}

#[test]
fn unresolved_rust_conversions_keep_the_written_path() {
    let source = "struct Failure;\n\
        impl From<u8> for Failure { fn from(_: u8) -> Self { Failure } }\n\
        impl From<u16> for Failure { fn from(_: u16) -> Self { Failure } }\n\
        fn convert() { external::read().map_err(Failure::from); }\n";
    with_indexed_files(&[("src/lib.rs", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let hit = runtime
            .block_on(
                server.search_text(Parameters(crate::mcp::types::SearchTextParams {
                    query: "from".into(),
                    word: Some(true),
                    case_sensitive: Some(true),
                    ..Default::default()
                })),
            )
            .expect("conversion")
            .0
            .matches
            .into_iter()
            .find(|hit| hit.line == 4)
            .expect("use");
        for params in [
            GoToDefinitionParams {
                target: hit.target_ref,
                ..Default::default()
            },
            GoToDefinitionParams {
                path: Some(hit.path),
                line: Some(hit.line),
                column: Some(hit.column),
                ..Default::default()
            },
        ] {
            let answer = runtime
                .block_on(server.go_to_definition(Parameters(params)))
                .expect("unknown input")
                .0;
            assert!(answer.matches.is_empty());
            assert_eq!(
                json!(answer)["next_actions"][0]["arguments"]["query"],
                "Failure::from"
            );
        }
    });
}

#[test]
fn rust_let_search_targets_distinguish_shadowed_bindings() {
    let source =
        "fn load() {\n    let output = 1;\n    let mut output = output;\n    output += 1;\n}\n";
    let files = [
        ("Cargo.toml", "[package]\nname = \"demo\"\n"),
        ("src/lib.rs", source),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        for (query, line) in [("let output", 2), ("let mut output", 3)] {
            let hit = runtime
                .block_on(
                    server.search_text(Parameters(crate::mcp::types::SearchTextParams {
                        query: query.into(),
                        ..Default::default()
                    })),
                )
                .expect("search binding")
                .0
                .matches
                .remove(0);
            assert_eq!(hit.column, column_of(source, line, "let"));
            let answers = navigation_answers(server, &json!({"target":hit.target_ref}));
            let definition = &answers[0].1["matches"][0];
            assert_eq!(definition["line"], line);
            assert_eq!(definition["column"], column_of(source, line, "output"));
            let references = &answers[2].1["matches"];
            assert!(
                references
                    .as_array()
                    .expect("binding references")
                    .iter()
                    .any(|r| r["line"] == line + 1)
            );
        }
    });
}

#[test]
fn rust_field_search_targets_follow_visibility_without_moving_the_match() {
    let source = r#"pub struct Color;
pub struct Palette { pub first: Color,
    pub secondary: Color,
    pub(crate) primary: Color, pub(in crate) muted: Color,
    /* pub decoy: Color */ pub nearby: Color,
}
fn read(p: Palette) { let _ = (p.secondary, p.primary, p.muted); }
struct Swatch { #[serde(serialize_with = "serialize_color")] value: Color }
fn serialize_color() {}
fn unknown() { let _ = external::get().primary; }
fn comment() { /* p.primary */ }
fn method() { external::get().primary(); external::get().primary (1); }
"#;
    let files = [
        ("Cargo.toml", "[package]\nname = \"demo\"\n"),
        ("src/lib.rs", source),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        for query in ["\"serialize_color\"", "serialize_color"] {
            let hits = runtime
                .block_on(
                    server.search_text(Parameters(crate::mcp::types::SearchTextParams {
                        query: query.to_owned(),
                        ..Default::default()
                    })),
                )
                .expect("search attribute")
                .0;
            let hit = hits
                .matches
                .iter()
                .find(|hit| hit.line == 8)
                .expect("attribute");
            for (tool, answer) in navigation_answers(server, &json!({"target": hit.target_ref})) {
                assert_eq!(
                    answer["target_selection"]["status"], "unresolved",
                    "{tool} {query}"
                );
                assert_eq!(answer["matches"], json!([]), "{tool} {query}");
            }
        }
        for (query, line, name) in [
            ("pub secondary", 3, Some("secondary")),
            ("pub secondary: Color", 3, Some("secondary")),
            ("secondary: Color", 3, Some("secondary")),
            ("pub(crate) primary", 4, Some("primary")),
            ("pub(in crate) muted", 4, Some("muted")),
            ("pub decoy", 5, None),
            ("pub struct Palette", 2, None),
        ] {
            let search = crate::mcp::types::SearchTextParams {
                query: query.to_owned(),
                ..Default::default()
            };
            let result = runtime
                .block_on(server.search_text(Parameters(search)))
                .expect("search")
                .0;
            let hit = &result.matches[0];
            assert_eq!(
                (hit.line, hit.column),
                (line, column_of(source, line, query))
            );
            let definitions = runtime
                .block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                    target: hit.target_ref.clone(),
                    ..Default::default()
                })))
                .expect("follow search target")
                .0
                .matches;
            let Some(name) = name else {
                // A field elsewhere on a comment or struct header line is not the target.
                assert!(
                    definitions
                        .iter()
                        .all(|d| d.kind.as_deref() != Some("field")),
                    "{query}"
                );
                continue;
            };
            assert_eq!(definitions.len(), 1, "{query}");
            let field = &definitions[0];
            assert_eq!(field.kind.as_deref(), Some("field"));
            assert_eq!(field.symbol, name, "{query}");
            assert_eq!(
                (field.line, field.column),
                (line, column_of(source, line, name))
            );
            assert_eq!(field.precision.as_deref(), Some("precise"));
            let references = runtime
                .block_on(server.find_references(Parameters(FindReferencesParams {
                    target: hit.target_ref.clone(),
                    include_definition: Some(false),
                    ..Default::default()
                })))
                .expect("follow field references")
                .0;
            if name == "primary" {
                assert_eq!(references.mode, NavigationMode::PrecisePartial);
                let action = &json!(references)["next_actions"][0];
                assert_eq!(action["tool"], "search_text");
                let search = serde_json::from_value(action["arguments"].clone()).expect("search");
                let possible = runtime
                    .block_on(server.search_text(Parameters(search)))
                    .expect("possible field reads")
                    .0;
                assert_eq!(
                    possible.matches.iter().map(|m| m.line).collect::<Vec<_>>(),
                    [7, 10, 11]
                );
                for candidate in possible.matches {
                    assert_eq!(
                        candidate.column,
                        column_of(source, candidate.line, ".primary")
                    );
                    let result = runtime
                        .block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                            target: candidate.target_ref,
                            ..Default::default()
                        })))
                        .expect("follow member candidate")
                        .0;
                    if candidate.line == 7 {
                        assert_eq!(result.matches.len(), 1);
                        assert_eq!(result.matches[0].line, field.line);
                        assert_eq!(result.matches[0].column, field.column);
                    } else {
                        assert!(result.matches.is_empty());
                    }
                }
            }
            let uses = references.matches;
            assert_eq!(uses.len(), 1, "{query}");
            assert_eq!(
                (uses[0].line, uses[0].column),
                (7, column_of(source, 7, name))
            );
            let read = serde_json::from_value(json!({
                "result_handle": result.result_handle,
                "match_id": hit.match_id,
                "presentation_mode": "json",
            }))
            .expect("read_match params");
            let proof = runtime
                .block_on(server.read_match(Parameters(read)))
                .expect("read original match")
                .structured_content
                .expect("JSON");
            assert_eq!(proof["line"], hit.line);
            assert_eq!(proof["column"], hit.column);
        }
    });
}

#[test]
fn rust_impl_definition_keeps_the_same_identity_when_followed() {
    let source = "struct A;\nimpl Trait for A { type Event = (); fn emit(&self) {} }\n";
    let files = [
        ("Cargo.toml", "[package]\nname = \"demo\"\n"),
        ("src/lib.rs", source),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        for name in ["Event", "emit"] {
            let direct = runtime
                .block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                    path: Some("src/lib.rs".to_owned()),
                    line: Some(2),
                    column: Some(column_of(source, 2, name)),
                    ..Default::default()
                })))
                .expect("definition")
                .0;
            let copied = runtime
                .block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                    target: direct.matches[0].target_ref.clone(),
                    ..Default::default()
                })))
                .expect("follow definition")
                .0;
            let id = copied
                .target_selection
                .expect("copied target")
                .selected_stable_symbol_id
                .expect("stable impl item identity");
            assert_eq!(
                direct
                    .target_selection
                    .expect("direct target")
                    .selected_stable_symbol_id
                    .as_ref(),
                Some(&id)
            );
            assert_eq!(direct.matches[0].stable_symbol_id.as_ref(), Some(&id));
        }
    });
}

#[test]
fn rust_write_macros_are_calls_even_without_parentheses() {
    let source = r#"struct Out;
impl Out {
    fn write_fmt(&mut self, _: std::fmt::Arguments<'_>) {}
}
fn render(out: &mut Out, other: &mut String) {
    writeln![out];
    write! { out, "ok" };
    write!(other, "ignored");
}
"#;
    let files = [
        ("Cargo.toml", "[package]\nname = \"demo\"\n"),
        ("src/lib.rs", source),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let incoming = runtime
            .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                path: Some("src/lib.rs".into()),
                line: Some(3),
                column: Some(column_of(source, 3, "write_fmt")),
                ..Default::default()
            })))
            .expect("write_fmt callers")
            .0;
        let outgoing = runtime
            .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                path: Some("src/lib.rs".into()),
                line: Some(5),
                column: Some(column_of(source, 5, "render")),
                ..Default::default()
            })))
            .expect("render calls")
            .0;
        for calls in [&incoming.matches, &outgoing.matches] {
            let sites = calls
                .iter()
                .filter(|call| call.source_symbol == "render" && call.target_symbol == "write_fmt")
                .map(|call| (call.call_line, call.call_column))
                .collect::<Vec<_>>();
            assert_eq!(sites, [(Some(6), Some(12)), (Some(7), Some(10))]);
        }
    });
}

#[test]
fn rust_tuple_patterns_are_references_but_not_calls() {
    let source = r#"struct Flag(bool);
enum Message {
    Shortcut(Flag),
}
fn update(message: Message) -> Message {
    match message {
        Message::Shortcut(Flag(on)) => Message::Shortcut(Flag(!on)),
    }
}
"#;
    let files = [
        ("Cargo.toml", "[package]\nname = \"demo\"\n"),
        ("src/lib.rs", source),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime should start");
        let references = runtime
            .block_on(server.find_references(Parameters(FindReferencesParams {
                path: Some("src/lib.rs".to_owned()),
                line: Some(3),
                column: Some(5),
                include_definition: Some(false),
                ..Default::default()
            })))
            .expect("uses of Shortcut")
            .0;
        let uses = references.matches.iter().map(|r| (r.line, r.column));
        assert_eq!(uses.collect::<Vec<_>>(), [(7, 18), (7, 49)]);
        let incoming = runtime
            .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                path: Some("src/lib.rs".to_owned()),
                line: Some(3),
                column: Some(5),
                symbol: Some("Shortcut".to_owned()),
                ..Default::default()
            })))
            .expect("callers of Shortcut")
            .0;
        let impact = runtime
            .block_on(server.impact_bundle(Parameters(ImpactBundleParams {
                symbol: "Shortcut".to_owned(),
                ..Default::default()
            })))
            .expect("impact of Shortcut")
            .0;
        assert_eq!(incoming.mode, NavigationMode::Precise);
        assert_eq!(impact.references.len(), 2);
        for calls in [&incoming.matches, &impact.incoming_calls] {
            assert_eq!(calls.len(), 1);
            assert_eq!(
                (calls[0].call_line, calls[0].call_column),
                (Some(7), Some(49))
            );
        }
        let outgoing = runtime
            .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                path: Some("src/lib.rs".to_owned()),
                line: Some(5),
                column: Some(4),
                ..Default::default()
            })))
            .expect("calls in update")
            .0;
        let calls = outgoing
            .matches
            .iter()
            .map(|call| (call.target_symbol.as_str(), call.call_column));
        assert_eq!(
            calls.collect::<Vec<_>>(),
            [("Flag", Some(58)), ("Shortcut", Some(49))]
        );
    });
}

#[test]
fn only_a_line_with_several_names_is_ambiguous() {
    let questions = [(1, Some("Reel")), (3, Some("size")), (1, None), (2, None)];
    let questions = questions.map(|(line, text)| ("src/lib.rs", line, text));
    ask_beside_open_names(&questions, |question, tool, answer| {
        if tool == "go_to_definition" {
            let is_ambiguous = question == ("src/lib.rs", 1, None);
            let expected = if is_ambiguous {
                json!(true)
            } else {
                Value::Null
            };
            assert_eq!(answer["ambiguous_location"], expected, "{question:?}");
            assert_eq!(answer["location_warning"].is_string(), is_ambiguous);
            let hint = answer["correction_hint"].as_str().unwrap_or_default();
            assert_eq!(hint.contains("ambiguous"), is_ambiguous, "{hint}");
        }
    });
}

#[test]
fn self_means_its_type_and_is_no_reference_to_it() {
    let questions = [
        ("src/lib.rs", 6, Some("Self")),
        ("src/lib.rs", 12, Some("Self")),
        ("src/lib.rs", 16, Some("Self")),
    ];
    ask_beside_open_names(&questions, |(_, line, _), tool, answer| {
        let (name, lines) = match line {
            6 | 16 => ("Reel", vec![1, 5, 8, 15, 20]),
            _ => ("Small", vec![8, 11]),
        };
        let matches = answer["matches"].as_array().expect("matches are a list");
        let found = matches.iter().map(|one| one["line"].as_u64());
        let found = found.collect::<Option<Vec<_>>>();
        match tool {
            "go_to_definition" | "find_declarations" => {
                assert_eq!(matches[0]["symbol"], name, "{tool}");
                assert_eq!(answer["mode"], "precise", "{tool}");
            }
            "find_references" => assert_eq!(found, Some(lines), "{name}"),
            _ => assert_ne!(answer["error_code"], "UNRESOLVED_NAME", "{tool} {name}"),
        }
    });
}

#[test]
fn self_in_a_macro_needs_the_same_type_in_the_expanded_impl() {
    let source = "pub struct Reel; mod other { pub struct Reel; }\n\
                  pub trait Small { fn small() -> Self; }\n\
                  macro_rules! keep { ($($item:item)*) => { $($item)* } }\n\
                  macro_rules! change { (impl Small for $t:tt $body:tt) => { impl Small for (other::Reel, u32) $body } }\n\
                  keep! { impl Small for (Reel, u16) { fn small() -> Self { todo!() } } }\n\
                  change! { impl Small for (Reel, u32) { fn small() -> Self { todo!() } } }\n\
                  unknown! { impl Small for (&str, u16) { fn small() -> Self { todo!() } } }\n\
                  macro_rules! omit { ($item:item) => {} }\n\
                  omit! { impl Small for (u8, u16) { fn small() -> Self { todo!() } } }\n";
    let files = [
        ("Cargo.toml", "[package]\nname = \"demo\"\n"),
        ("src/lib.rs", source),
    ];
    with_indexed_files(&files, |server| {
        for line in [5, 6, 7, 9] {
            let column = column_of(source, line, "Self");
            let question = json!({"path": "src/lib.rs", "line": line, "column": column});
            for (tool, answer) in navigation_answers(server, &question) {
                let message = answer["message"].as_str().expect("an explanation");
                let expected = if line == 5 {
                    "`(Reel, u16)`"
                } else {
                    "cannot tell"
                };
                assert!(message.contains(expected), "{tool} at {line}: {message}");
                assert_eq!(answer["matches"], json!([]), "{tool} at {line}");
                assert_eq!(
                    answer["completeness"]["complete"], false,
                    "{tool} at {line}"
                );
                let next = &answer["next_actions"][0]["arguments"];
                assert_eq!(
                    next["line"].as_u64(),
                    (line == 5).then_some(5),
                    "{tool} at {line}"
                );
            }
        }
    });
}

#[test]
fn self_can_stand_for_a_type_without_a_declaration() {
    let long = format!("({})", vec!["u8"; 5_000].join(", "));
    let types = [
        // Source spelling, normalized display text, and optional linkable type.
        ("&'a Reel", "&'a Reel", Some("Reel")),
        (
            "(String,\n    shapes::Case<T>)",
            "(String, shapes::Case<T>)",
            Some("Case"),
        ),
        ("[u8]", "[u8]", None),
        ("&'a T", "&'a T", None),
        (&long, &format!("{}...", &long[..512]), None),
    ];
    let mut source = "pub mod shapes { pub struct Case<T>(pub T); }\npub struct Reel;\n\
                      pub trait Small { fn small() -> Self; }\n"
        .to_owned();
    let lines = types.map(|(written, ..)| {
        source += &format!("impl<'a, T> Small for {written} {{\nfn small() -> Self {{}}\n}}\n");
        source.lines().count() - 1
    });
    let files = [
        ("Cargo.toml", "[package]\nname = \"demo\"\n"),
        ("src/lib.rs", &source),
    ];
    with_indexed_files(&files, |server| {
        for ((_, named, part), line) in types.into_iter().zip(lines) {
            let question = json!({"path": "src/lib.rs", "line": line, "column": 15});
            for (tool, answer) in navigation_answers(server, &question) {
                let expected = format!(
                    "`Self` stands for the type `{named}` here, which has no declaration of its own."
                );
                assert_eq!(answer["message"], expected, "{tool}");
                assert_eq!(answer["matches"], json!([]), "{tool} {named}");
                assert_eq!(answer["completeness"]["complete"], false, "{tool} {named}");
                assert!(answer.to_string().len() < 10_000, "{tool} {named}");
                let next = &answer["next_actions"][0]["arguments"];
                assert_eq!(next.is_object(), part.is_some(), "{tool} {named}");
                if let Some(part) = part {
                    let (_, found) = navigation_answers(server, next).remove(0);
                    assert_eq!(found["matches"][0]["symbol"], part, "{next}");
                    assert_eq!(found["mode"], "precise", "{next}");
                }
            }
        }
    });
}

#[test]
fn rust_navigation_is_precise_without_rust_analyzer() {
    let workspace_root = temp_workspace_root("own-rust-index");
    let bin_dir = temp_workspace_root("own-rust-index-bin");
    fs::create_dir_all(workspace_root.join("src")).expect("failed to create source fixture");
    fs::create_dir_all(&bin_dir).expect("failed to create fake bin dir");
    // Simulate the rustup shim when the rust-analyzer component is missing.
    write_fake_precise_generator_script_with_body(
        &bin_dir,
        "rust-analyzer",
        "#!/bin/sh\necho \"error: Unknown binary 'rust-analyzer' in official toolchain\" >&2\nexit 1\n",
    );
    for (path, contents) in [
        ("Cargo.toml", "[package]\nname = \"demo\"\n"),
        (
            "src/one.rs",
            "pub struct One;\nimpl One { pub fn apply(&self) {} }\n",
        ),
        (
            "src/two.rs",
            "pub struct Two;\nimpl Two { pub fn apply(&self) {} }\n",
        ),
        (
            "src/lib.rs",
            "mod one;\nmod two;\nuse outside::Thing;\n\
             pub fn run(one: one::One, two: two::Two, thing: Thing) {\n\
             one.apply();\ntwo.apply();\nthing.apply();\n}\n\
             pub struct Shape { size: u8 }\nimpl Shape {\n\
             fn double(&self) -> u8 { self.size + self.size }\n}\n\
             pub fn check(size: u8) {\nassert!(size > 0);\nSome(size).take();\n}\n\
             pub fn shape(size: u8) -> Shape { Shape { size } }\n\
             pub fn width(shape: Shape) -> u8 { let Shape { size } = shape; size }\n",
        ),
        ("tool.py", "def lonely():\n    return 1\n"),
    ] {
        fs::write(workspace_root.join(path), contents).expect("failed to write fixture");
    }

    with_fake_precise_generator_path(&bin_dir, || {
        let server = FriggMcpServer::new(
            FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
                .expect("workspace root must produce valid config"),
        );
        let workspace = server
            .known_workspaces()
            .into_iter()
            .next()
            .expect("server should register workspace");
        let runtime = tokio::runtime::Runtime::new().expect("runtime should start");
        let definition = |line: usize, column: usize| {
            let params = GoToDefinitionParams {
                path: Some("src/lib.rs".to_owned()),
                line: Some(line),
                column: Some(column),
                ..Default::default()
            };
            let response = runtime
                .block_on(server.go_to_definition(Parameters(params)))
                .expect("a definition should be found")
                .0;
            let places = response.matches.into_iter();
            let places = places.map(|found| (found.path, found.line, found.precision));
            places.collect::<Vec<_>>()
        };
        let declaration = |line: usize, column: usize| {
            let params = FindDeclarationsParams {
                path: Some("src/lib.rs".to_owned()),
                line: Some(line),
                column: Some(column),
                ..Default::default()
            };
            let response = runtime
                .block_on(server.find_declarations(Parameters(params)))
                .expect("a declaration should be found")
                .0;
            let places = response.matches.into_iter();
            let places = places.map(|found| (found.path, found.line, found.precision));
            places.collect::<Vec<_>>()
        };
        let index = workspace_root.join(".frigg/rust/index.sources");
        let made_from = || fs::read_to_string(&index).unwrap_or_default();
        let wait_for_another = |old: &str| {
            for _ in 0..400 {
                let new = made_from();
                if !new.is_empty() && new != old {
                    return new;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            panic!("the index should have been written");
        };

        // Compare retry hints across navigation tools while generation is pending.
        let announcing = |path: &str, line: usize, column: usize| {
            macro_rules! ask {
                ($($tool:ident($params:ident)),*) => {
                    [$({
                        let params = $params {
                            path: Some(path.to_owned()),
                            line: Some(line),
                            column: Some(column),
                            limit: Some(1),
                            response_mode: Some(ResponseMode::Full),
                            ..Default::default()
                        };
                        let response = runtime
                            .block_on(server.$tool(Parameters(params)))
                            .expect("there should be an answer")
                            .0;
                        let answer = serde_json::to_value(&response).expect("an answer is JSON");
                        let reason = &answer["metadata"]["precise_absence_reason"];
                        let is_awaited = reason == "precise_data_is_being_written";
                        assert_eq!(response.recovery.announces_precise_data(), is_awaited);
                        let hint = answer["correction_hint"].as_str().unwrap_or_default();
                        assert_eq!(hint.contains("Repeat the same call"), is_awaited);
                        // A continuation cannot span heuristic and precise result sets.
                        let completeness = response.completeness;
                        let can_continue = completeness.continuation.is_some();
                        assert_eq!(can_continue, completeness.truncated && !is_awaited);
                        (stringify!($tool), is_awaited)
                    }),*]
                };
            }
            let answers = ask![
                go_to_definition(GoToDefinitionParams),
                find_declarations(FindDeclarationsParams),
                find_references(FindReferencesParams),
                find_implementations(FindImplementationsParams),
                incoming_calls(IncomingCallsParams),
                outgoing_calls(OutgoingCallsParams)
            ];
            let answers = answers.into_iter().filter(|(_, is_awaited)| *is_awaited);
            answers.map(|(tool, _)| tool).collect::<Vec<_>>()
        };
        let every_tool = [
            "go_to_definition",
            "find_declarations",
            "find_references",
            "find_implementations",
            "incoming_calls",
            "outgoing_calls",
        ];
        // Hold the writer lock to make the pending state observable.
        let hold_index = || {
            let _ = fs::create_dir(workspace_root.join(".frigg"));
            let path = workspace_root.join(".frigg/rust-lock.unfinished");
            let file = fs::File::create(path).expect("failed to open the lock");
            file.lock().expect("failed to lock");
            file
        };

        // A missing index alone does not justify a retry hint.
        assert!(announcing("src/two.rs", 2, 19).is_empty());
        let held = hold_index();
        server.maybe_spawn_workspace_precise_generation_for_paths(
            &workspace,
            &["Cargo.toml".to_owned()],
            &[],
        );
        // Wait for tool lookup to select the built-in resolver.
        for _ in 0..400 {
            if !announcing("src/two.rs", 2, 19).is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        assert_eq!(announcing("src/two.rs", 2, 19), every_tool);
        assert!(announcing("tool.py", 1, 5).is_empty());
        drop(held);
        let first = wait_for_another("");
        let precise = Some("precise".to_owned());
        assert_eq!(
            definition(5, 6),
            [("src/one.rs".to_owned(), 2, precise.clone())]
        );
        assert!(announcing("src/two.rs", 2, 19).is_empty());
        assert_eq!(
            definition(6, 6),
            [("src/two.rs".to_owned(), 2, precise.clone())]
        );
        // The external receiver cannot identify either local `apply` method.
        let guess = definition(7, 8);
        assert!(guess.iter().all(|(.., precision)| *precision != precise));
        let variable = [("src/lib.rs".to_owned(), 4, precise.clone())];
        assert_eq!(definition(7, 2), variable);
        // The enclosing function does not define external names or operators.
        for (line, column) in [(13, 20), (14, 2), (14, 14), (15, 2), (15, 13)] {
            let guess = definition(line, column);
            assert!(guess.iter().all(|(.., precision)| *precision != precise));
        }
        // Struct shorthand refers to both field and variable. A pattern binds the variable.
        let both = [9, 17].map(|line| ("src/lib.rs".to_owned(), line, precise.clone()));
        assert_eq!(definition(17, 43), both);
        assert_eq!(definition(18, 48), both[..1]);
        assert_eq!(declaration(17, 43), both);
        assert_eq!(declaration(11, 31), both[..1]);
        // Adding the name must preserve both cursor matches.
        let named = json!({"symbol": "size", "path": "src/lib.rs", "line": 17, "column": 43});
        for (tool, answer) in navigation_answers(&server, &named).into_iter().take(2) {
            let rows = answer["matches"].as_array().expect("there are rows").iter();
            let lines = rows.map(|row| row["line"].as_u64()).collect::<Vec<_>>();
            assert_eq!(lines, [Some(9), Some(17)], "{tool}");
        }
        assert_eq!(declaration(7, 2), variable);
        // A cursor on a declaration keyword selects the declared symbol.
        let around = [("src/lib.rs".to_owned(), 13, precise.clone())];
        assert_eq!(definition(13, 6), around);
        assert!(
            !workspace_root
                .join(".frigg/scip")
                .join("rust.scip")
                .exists(),
            "what is in this directory also counts in ranking"
        );

        let references = |path: &str, line: usize, column: usize| {
            let params = FindReferencesParams {
                path: Some(path.to_owned()),
                line: Some(line),
                column: Some(column),
                include_definition: Some(false),
                ..Default::default()
            };
            let response = runtime
                .block_on(server.find_references(Parameters(params)))
                .expect("references should be found")
                .0;
            let places = response.matches.into_iter();
            let places = places.map(|found| (found.path, found.line, found.column));
            (response.mode, places.collect::<Vec<_>>())
        };
        // Keep each method's references separate. The unresolved external call limits
        // coverage but belongs to neither result set.
        let partial = NavigationMode::PrecisePartial;
        let one = (partial, vec![("src/lib.rs".to_owned(), 5, 5)]);
        let two = (partial, vec![("src/lib.rs".to_owned(), 6, 5)]);
        assert_eq!(references("src/two.rs", 2, 19), two);
        assert_eq!(references("src/lib.rs", 5, 6), one);
        // SCIP-only fields and variables must not resolve to enclosing symbols.
        let field = [(11, 31), (11, 43), (17, 43), (18, 48)]
            .map(|(line, column)| ("src/lib.rs".to_owned(), line, column));
        let field = (NavigationMode::Precise, field.to_vec());
        assert_eq!(references("src/lib.rs", 9, 21), field);
        let variable = vec![("src/lib.rs".to_owned(), 6, 1)];
        let variable = (NavigationMode::Precise, variable);
        assert_eq!(references("src/lib.rs", 4, 28), variable);

        let incoming = |path: &str, line: usize, column: usize| {
            let params = IncomingCallsParams {
                path: Some(path.to_owned()),
                line: Some(line),
                column: Some(column),
                ..Default::default()
            };
            let response = runtime.block_on(server.incoming_calls(Parameters(params)));
            let response = response.expect("calls should be found").0;
            let callers = response.matches.into_iter();
            let callers = callers.map(|call| call.source_symbol).collect::<Vec<_>>();
            (response.mode, response.completeness.complete, callers)
        };
        // The unresolved receiver also limits incoming call coverage.
        let run = vec!["run".to_owned()];
        assert_eq!(incoming("src/two.rs", 2, 19), (partial, false, run));
        assert_eq!(
            incoming("src/lib.rs", 13, 8),
            (NavigationMode::Precise, true, Vec::new())
        );
        // A Rust index cannot establish that a Python function has no callers.
        assert_eq!(
            incoming("tool.py", 1, 5),
            (NavigationMode::HeuristicNoPrecise, false, Vec::new())
        );
        let params = IncomingCallsParams {
            path: Some("tool.py".to_owned()),
            line: Some(1),
            column: Some(5),
            ..Default::default()
        };
        let response = runtime.block_on(server.incoming_calls(Parameters(params)));
        let availability = response.expect("there should be an answer").0.availability;
        assert_eq!(
            availability.and_then(|availability| availability.reason),
            Some("no_scip_artifacts_discovered".to_owned())
        );
        let outgoing = |line: usize, column: usize| {
            let params = OutgoingCallsParams {
                path: Some("src/lib.rs".to_owned()),
                line: Some(line),
                column: Some(column),
                ..Default::default()
            };
            let response = runtime.block_on(server.outgoing_calls(Parameters(params)));
            let response = response.expect("calls should be found").0;
            let targets = response.matches.into_iter();
            let targets = targets.map(|call| (call.path, call.line));
            (response.mode, targets.collect::<Vec<_>>())
        };
        let both = ["src/one.rs", "src/two.rs"].map(|path| (path.to_owned(), 2));
        assert_eq!(outgoing(4, 8), (partial, both.to_vec()));

        // The first request after an edit should trigger a rebuild and return a retry hint.
        let held = hold_index();
        fs::write(
            workspace_root.join("src/two.rs"),
            "\n\npub struct Two;\nimpl Two { pub fn apply(&self) {} }\n",
        )
        .expect("failed to edit fixture");
        assert!(!definition(6, 6).is_empty());
        assert_eq!(announcing("src/two.rs", 4, 19), every_tool);
        assert!(announcing("tool.py", 1, 5).is_empty());
        let impact = ImpactBundleParams {
            symbol: "Two".to_owned(),
            ..Default::default()
        };
        let impact = || runtime.block_on(server.impact_bundle(Parameters(impact.clone())));
        let is_awaited = || {
            let impact = impact().expect("there should be an answer").0;
            impact.recovery.announces_precise_data()
        };
        assert!(is_awaited());
        // Field lookup is retryable because the corpus omits fields.
        let field = || {
            let params = GoToDefinitionParams {
                symbol: Some("size".to_owned()),
                ..Default::default()
            };
            let answer = runtime.block_on(server.go_to_definition(Parameters(params)));
            answer.map(|answer| answer.0.matches.len())
        };
        let error = field().expect_err("the field should not be known yet");
        let detail = error.data.expect("the error should have details");
        assert_eq!(detail["error_code"], "resource_not_found");
        assert_eq!(detail["retryable"], true);
        drop(held);
        wait_for_another(&first);
        let own_answer = [("src/two.rs".to_owned(), 4, precise.clone())];
        assert_eq!(definition(6, 6), own_answer);
        assert!(announcing("src/two.rs", 4, 19).is_empty());
        assert!(!is_awaited());
        assert!(field().is_ok_and(|found| found > 0));

        // Use conflicting definitions to test precedence only when external SCIP covers Rust.
        let place_index = |name: &str, extension: &str| {
            let directory = workspace_root.join(".frigg/scip");
            fs::create_dir_all(&directory).expect("failed to create the directory for indexes");
            let symbol = format!("other {extension} demo . One#apply().");
            let index = serde_json::json!({"documents": [
                {"relative_path": format!("src/lib.{extension}"), "occurrences": [
                    {"symbol": symbol, "range": [5, 4, 9]},
                ]},
                {"relative_path": format!("src/one.{extension}"), "occurrences": [
                    {"symbol": symbol, "range": [1, 18, 23], "symbol_roles": 1},
                ], "symbols": [{"symbol": symbol, "display_name": "apply"}]},
            ]});
            fs::write(directory.join(name), index.to_string()).expect("failed to write an index");
        };
        place_index("first.json", "java");
        assert_eq!(definition(6, 6), own_answer);
        place_index("second.json", "rs");
        let other_answer = [("src/one.rs".to_owned(), 2, precise)];
        assert_eq!(definition(6, 6), other_answer);
        fs::remove_file(workspace_root.join(".frigg/scip/second.json"))
            .expect("failed to remove an index");
        assert_eq!(definition(6, 6), own_answer);
        // Protobuf coverage must include Rust even when another language appears first.
        let third = fs::File::create(workspace_root.join(".frigg/scip/third.scip"))
            .expect("failed to create an index");
        let metadata = ScipMetadata {
            tool_name: "other",
            tool_version: "1",
            project_root: "file:///demo",
        };
        let mut third = ScipWriter::new(third, &metadata).expect("metadata should be written");
        let symbol = "other rs demo . One#apply().";
        for (relative_path, range, symbol_roles) in [
            ("src/One.java", ScipRange::on_line(0, 0, 1), 0),
            ("src/lib.rs", ScipRange::on_line(5, 4, 9), 0),
            ("src/one.rs", ScipRange::on_line(1, 18, 23), 1),
        ] {
            let document = ScipDocument {
                language: "",
                relative_path,
                occurrences: &[ScipOccurrence {
                    symbol,
                    range,
                    symbol_roles,
                }],
                symbols: &[ScipSymbol {
                    symbol,
                    display_name: "apply",
                    kind: ScipSymbolKind::Method,
                    relationships: &[],
                }],
            };
            let written = third.write_document(&document);
            written.expect("a document should be written");
        }
        third.finish().expect("the index should be complete");
        assert_eq!(definition(6, 6), other_answer);
    });

    let _ = fs::remove_dir_all(workspace_root);
    let _ = fs::remove_dir_all(bin_dir);
}
