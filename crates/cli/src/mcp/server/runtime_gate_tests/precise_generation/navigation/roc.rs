//! Roc navigation for calls implicit in operators, pipelines, and record builders,
//! and for bindings that share a source location with a record field.

use super::*;

mod legacy;

#[test]
fn roc_annotated_local_calls_follow_the_body_in_its_own_scope() {
    let source = "step = |n| n
run = |n| {
    step : U64 -> U64
    step = |x| if x == 0 { x } else { step(x - 1) }
    step(n)
}
other = step(1)
";
    with_indexed_files(&[("main.roc", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let hit = runtime
            .block_on(server.search_symbol(Parameters(SearchSymbolParams {
                query: "step".into(),
                ..Default::default()
            })))
            .expect("search")
            .0
            .matches
            .into_iter()
            .find(|hit| hit.line == 3)
            .expect("annotated local");
        let definition = runtime
            .block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                path: Some("main.roc".into()),
                line: Some(5),
                column: Some(5),
                ..Default::default()
            })))
            .expect("local definition")
            .0;
        assert_eq!(definition.matches[0].line, 4);
        for target in [hit.target_ref, definition.matches[0].target_ref.clone()] {
            let incoming = runtime
                .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                    target: target.clone(),
                    ..Default::default()
                })))
                .expect("local callers")
                .0;
            let mut lines = incoming
                .matches
                .iter()
                .map(|m| m.call_line)
                .collect::<Vec<_>>();
            lines.sort_unstable();
            assert_eq!(lines, [Some(4), Some(5)]);
            let outgoing = runtime
                .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                    target,
                    ..Default::default()
                })))
                .expect("recursive call")
                .0;
            assert_eq!(outgoing.matches.len(), 1);
            assert_eq!(outgoing.matches[0].call_line, Some(4));
        }
    });
}

#[test]
fn roc_nested_inspection_keeps_both_hooks_selectable() {
    let source = r#"Cmd := [].{
    Err := [TimedOut].{ to_inspect : Err -> Str }
    Output := [Success].{ to_inspect : Output -> Str }
}
show : Try(Cmd.Output, [Failed(Cmd.Err)]) -> Str
show = |result| Str.inspect(result)
"#;
    with_indexed_files(&[("Cmd.roc", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let answer = runtime
            .block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                path: Some("Cmd.roc".into()),
                line: Some(6),
                column: Some(column_of(source, 6, ")")),
                ..Default::default()
            })))
            .expect("inspection dependencies")
            .0;
        let selection = serde_json::to_value(answer.target_selection).expect("choices");
        assert_eq!(
            selection["status"], "disambiguation_required",
            "{selection}"
        );
        assert_eq!(selection["candidate_count"], 2);
        assert_eq!(selection["candidates"][0]["line"], 2);
        assert_eq!(selection["candidates"][1]["line"], 3);
    });
}

#[test]
fn roc_operators_do_not_navigate_to_an_operand_without_a_hook() {
    let source = "right = 1\nexpect 2 == right\nexpect 2 != right\nexpect 2 < right\nexpect 2 > right\nexpect 2 <= right\nexpect 2 >= right\na = 2 + right\nb = 2 - right\n";
    with_indexed_files(&[("main.roc", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        for operator in ["==", "!=", "<", ">", "<=", ">=", "+", "-"] {
            let hit = runtime
                .block_on(
                    server.search_text(Parameters(crate::mcp::types::SearchTextParams {
                        query: operator.to_owned(),
                        ..Default::default()
                    })),
                )
                .expect("comparison")
                .0
                .matches
                .remove(0);
            for params in [
                GoToDefinitionParams {
                    target: hit.target_ref,
                    ..Default::default()
                },
                GoToDefinitionParams {
                    path: Some(hit.path),
                    line: Some(hit.line),
                    column: Some(hit.column + operator.len() - 1),
                    ..Default::default()
                },
            ] {
                let answer = runtime
                    .block_on(server.go_to_definition(Parameters(params)))
                    .expect("operator")
                    .0;
                assert!(answer.matches.is_empty());
                assert!(!answer.completeness.complete);
                assert_eq!(
                    answer.target_selection.expect("selection").symbol_query,
                    operator
                );
            }
        }
    });
}

#[test]
fn roc_opaque_union_types_and_patterns_are_references_but_not_constructors() {
    let source = "module [repack]\nPacket a := [Data a, Empty]\n\
                  repack : Packet (List U8) -> Packet (Items(U8))\n\
                  repack = |@Packet(x)| @Packet(x)\n\
                  Items a : List a\n";
    with_indexed_files(&[("Packet.roc", source)], |server| {
        let packet = navigation_answers(
            server,
            &json!({"path":"Packet.roc", "line":2, "column":1, "include_definition":false}),
        );
        let refs = packet[2].1["matches"].as_array().expect("wrapper uses");
        assert_eq!(refs.len(), 4);
        let repack =
            navigation_answers(server, &json!({"path":"Packet.roc", "line":4, "column":1}));
        for answer in [&packet[4].1, &repack[5].1] {
            let calls = answer["matches"].as_array().expect("wrapper calls");
            assert_eq!(calls.len(), 1);
            assert_eq!(calls[0]["call_line"], 4);
            assert_eq!(calls[0]["call_column"], 24);
        }
        let items = navigation_answers(
            server,
            &json!({"path":"Packet.roc", "line":5, "column":1, "include_definition":false}),
        );
        assert_eq!(items[2].1["matches"][0]["line"], 3);
        assert_eq!(items[4].1["matches"], json!([]));
    });
}

#[test]
fn an_untyped_roc_pattern_offers_declarations_without_choosing_a_union() {
    let source = "ConnectErr : [TimedOut, Refused]\nStreamErr : [TimedOut, Busy]\n\
                  show = |err| match err {\n    TimedOut => 0\n    Busy => 1\n}\n";
    with_indexed_files(&[("Main.roc", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        for (line, expected) in [(4, &[1, 2][..]), (5, &[2][..])] {
            let question = json!({"path":"Main.roc", "line":line, "column":5});
            for (tool, answer) in navigation_answers(server, &question) {
                if !matches!(tool, "go_to_definition" | "find_declarations") {
                    continue;
                }
                assert_eq!(answer["matches"], json!([]));
                assert_eq!(answer["error_code"], "UNRESOLVED_NAME");
                let action = &answer["next_actions"][0];
                assert_eq!(action["tool"], "search_symbol");
                let params = serde_json::from_value(action["arguments"].clone()).expect("lookup");
                let results = runtime
                    .block_on(server.search_symbol(Parameters(params)))
                    .expect("symbols")
                    .0;
                let mut lines = results.matches.iter().map(|m| m.line).collect::<Vec<_>>();
                lines.sort_unstable();
                assert_eq!(lines, expected, "{tool} at {line}");
            }
        }
    });
}

#[test]
fn roc_import_paths_are_files_even_when_the_basename_is_a_symbol() {
    let source = "import \"page.html\" as html : List(U8)\npage = 1\nbody = html\n";
    with_indexed_files(
        &[
            ("web/Main.roc", source),
            ("web/page.html", "hello"),
            ("page.html", "other"),
        ],
        |server| {
            let runtime = tokio::runtime::Runtime::new().expect("runtime");
            let hit = runtime
                .block_on(
                    server.search_text(Parameters(crate::mcp::types::SearchTextParams {
                        query: "page.html".into(),
                        ..Default::default()
                    })),
                )
                .expect("import")
                .0
                .matches
                .remove(0);
            for question in [
                json!({"path":"web/Main.roc", "line":1, "column":8}),
                json!({"target":hit.target_ref}),
            ] {
                for (tool, answer) in navigation_answers(server, &question) {
                    if matches!(tool, "go_to_definition" | "find_references") {
                        assert_eq!(answer["matches"], json!([]), "{tool}");
                        assert_eq!(answer["target_selection"]["symbol_query"], "page.html");
                    }
                    if tool == "go_to_definition" {
                        let action = &answer["next_actions"][0];
                        assert_eq!(action["tool"], "list_files");
                        let params = serde_json::from_value(action["arguments"].clone())
                            .expect("file lookup");
                        let files = runtime
                            .block_on(server.list_files(Parameters(params)))
                            .expect("asset")
                            .0
                            .files;
                        assert_eq!(files.len(), 1);
                        assert_eq!(files[0].path, "web/page.html");
                    }
                }
            }
        },
    );
}

#[test]
fn roc_dropped_arguments_keep_their_spelling_for_navigation() {
    let source = r#"app "preview" packages { cli: "example" } imports [Task, Stdout] provides [main] to cli
main =
    Task.attempt (read left) \result ->
        when result is
            Ok beforeLines ->
                Task.attempt (read right) \next ->
                    when next is
                        Ok afterLines ->
                            {} <- Stdout.line (Str.joinWith (render { color: Bool.true } beforeLines afterLines) "\n") |> await
                            Task.ok {}
                        Err msg -> Task.err msg
            Err msg -> Task.err msg
"#;
    with_indexed_files(&[("main.roc", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let hit = runtime
            .block_on(
                server.search_text(Parameters(crate::mcp::types::SearchTextParams {
                    query: "beforeLines".into(),
                    ..Default::default()
                })),
            )
            .expect("text hits")
            .0
            .matches
            .into_iter()
            .find(|row| row.line == 9)
            .expect("argument");
        for question in [
            json!({"path":"main.roc", "line":9, "column":hit.column}),
            json!({"target":hit.target_ref}),
        ] {
            for (tool, answer) in navigation_answers(server, &question) {
                if matches!(tool, "go_to_definition" | "find_references") {
                    assert_eq!(answer["target_selection"]["symbol_query"], "beforeLines");
                    assert_eq!(answer["target_selection"]["status"], "unresolved");
                    assert_eq!(answer["completeness"]["complete"], false);
                }
            }
        }
    });
}

#[test]
fn roc_bare_pipeline_stages_are_calls_but_passed_functions_are_not() {
    let source = "module [run]
step = |x| x
run = |x| [x |> step, step]
expect
    result = [1] |> List.map(step) |> step
    result == [1]
expect
    { value } = { value: 1 } |> step
    value == 1
";
    with_indexed_files(&[("Steps.roc", source)], |server| {
        let at = |line| {
            navigation_answers(
                server,
                &json!({"path":"Steps.roc", "line":line, "column":1}),
            )
        };
        let step = at(2);
        let incoming = step[4].1["matches"].as_array().expect("call sites");
        assert_eq!(incoming.len(), 3);
        for (line, column) in [(3, 17), (5, 39), (8, 33)] {
            assert!(
                incoming
                    .iter()
                    .any(|hit| hit["call_line"] == line && hit["call_column"] == column),
                "{incoming:?}"
            );
        }
        assert!(
            incoming
                .iter()
                .any(|hit| hit["call_line"] == 8 && hit["source_symbol"] == "Steps.roc")
        );
        let run = at(3);
        let outgoing = run[5].1["matches"].as_array().expect("called stages");
        assert_eq!(outgoing.len(), 1);
        assert_eq!(outgoing[0]["call_column"], 17);
    });
}

#[test]
fn roc_error_propagation_keeps_callback_and_guarded_calls_in_the_function() {
    let source = "module [visit]
check = |x| Ok(x)
apply = |x, f| f(x)
done = |x| Ok(x)
visit = |item|
    check(item)?
    child = item |> apply(|x|
        check(x)?

        Ok(x))
        |> done
    when child is
        Ok(next) if !(next == item) -> visit(next)
        _ -> done(item)
other = |x| done(x)
";
    with_indexed_files(&[("Walk.roc", source)], |server| {
        let visit = navigation_answers(server, &json!({"path":"Walk.roc","line":5,"column":1}));
        let calls = visit[5].1["matches"].as_array().expect("outgoing calls");
        let mut lines: Vec<_> = calls
            .iter()
            .map(|c| c["call_line"].as_u64().expect("call site line"))
            .collect();
        lines.sort_unstable();
        assert_eq!(lines, [6, 7, 8, 11, 13, 14]);
    });
}

#[test]
fn roc_parenthesized_field_is_called_only_in_callee_position() {
    let source = "module [run, pass]\nApi : { apply : U64 -> U64 }\n\
                  run : Api -> U64\nrun = |api| (api.apply)(1)\n\
                  pass : Api -> U64\npass = |api| identity(api.apply)(2)\n";
    with_indexed_files(&[("Api.roc", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let incoming = runtime
            .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                path: Some("Api.roc".to_owned()),
                line: Some(2),
                column: Some(column_of(source, 2, "apply")),
                ..Default::default()
            })))
            .expect("callers of the record field")
            .0;
        assert_eq!(incoming.matches.len(), 1);
        assert_eq!(incoming.matches[0].call_line, Some(4));
    });
}

#[test]
fn roc_tuple_impact_coordinates_select_the_binding_inside_the_pattern() {
    let source = r#"interface Steps exposes [take] imports []
take = \state ->
    when symbol state 'x' is
        Ok start ->
            (value, rest) = parse start \byte -> byte != 'x'

            symbol rest 'x'
            |> Result.map \end ->
                ((state, value), end)

        Err _ ->
            (value, rest) = parse state \byte -> byte != ' '

            Ok ((state, value), rest)

render = \items ->
    items |> List.map \item ->
        (_, source) = split item.source
        (_, target) = split item.target
        (source, target)
"#;
    with_indexed_files(&[("Steps.roc", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let hits = runtime
            .block_on(
                server.search_text(Parameters(crate::mcp::types::SearchTextParams {
                    query: "value".into(),
                    ..Default::default()
                })),
            )
            .expect("tuple bindings and uses")
            .0;
        let usage = hits
            .matches
            .iter()
            .find(|hit| hit.line == 14)
            .expect("second arm");
        let impact = runtime
            .block_on(server.impact_bundle(Parameters(ImpactBundleParams {
                target: usage.target_ref.clone(),
                ..Default::default()
            })))
            .expect("impact of the second binding")
            .0;
        let binding = &impact.symbols[0];
        assert_eq!(
            (binding.line, binding.column),
            (12, Some(column_of(source, 12, "value")))
        );
        let references = runtime
            .block_on(server.find_references(Parameters(FindReferencesParams {
                path: Some(binding.path.clone()),
                line: Some(binding.line),
                column: binding.column,
                include_definition: Some(false),
                ..Default::default()
            })))
            .expect("follow the displayed location")
            .0;
        assert_eq!(references.matches.len(), 1);
        assert_eq!(references.matches[0].line, usage.line);

        let symbols = runtime
            .block_on(server.search_symbol(Parameters(SearchSymbolParams {
                query: "target".into(),
                ..Default::default()
            })))
            .expect("binding after a discard")
            .0;
        let hit = symbols.matches.first().expect("second tuple binding");
        let expected = (19, Some(column_of(source, 19, "target")));
        assert_eq!((hit.line, hit.column), expected);
        let impact = runtime
            .block_on(server.impact_bundle(Parameters(ImpactBundleParams {
                target: hit.target_ref.clone(),
                ..Default::default()
            })))
            .expect("impact of the selected symbol")
            .0;
        let binding = &impact.symbols[0];
        assert_eq!((binding.line, binding.column), expected);
    });
}

#[test]
fn roc_recovered_outline_stays_partial_through_its_last_page() {
    use crate::mcp::types::{DocumentSymbolsParams, ResultIncompleteReason};

    let mut source = String::from("interface Parser exposes [read0] imports []\n");
    for n in 0..5 {
        source.push_str(&format!(
            "read{n} =\n    (buf, _) <- take byte (stop \"}}\")\n        |> map\n    buf\n"
        ));
    }
    source.push_str("byte : Parser U8\nbyte = \\input -> input\n");
    with_indexed_files(&[("Parser.roc", &source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let page = |continuation| {
            runtime
                .block_on(server.document_symbols(Parameters(DocumentSymbolsParams {
                    path: "Parser.roc".into(),
                    limit: Some(4),
                    continuation,
                    ..Default::default()
                })))
                .expect("recovered outline")
                .0
        };
        let first = page(None);
        assert!(first.truncated);
        let last = page(Some(
            first.completeness.continuation.clone().expect("next page"),
        ));
        assert!(!last.truncated);
        for page in [&first, &last] {
            assert!(!page.completeness.complete);
            assert_eq!(page.completeness.total, None);
            assert_eq!(
                page.completeness.incomplete_reasons,
                [ResultIncompleteReason::DiagnosticCoverage]
            );
        }
        let names: Vec<_> = first
            .symbols
            .iter()
            .chain(&last.symbols)
            .map(|s| s.symbol.as_str())
            .collect();
        assert_eq!(names, ["read0", "read1", "read2", "read3", "read4", "byte"]);
        // `take byte (stop ...)` passes `byte` as a value, not a callee.
        let calls = runtime
            .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                path: Some("Parser.roc".into()),
                line: Some(23),
                column: Some(1),
                ..Default::default()
            })))
            .expect("incoming calls to byte")
            .0;
        assert!(calls.matches.is_empty());
    });
}

#[test]
fn roc_outline_recovers_a_signature_and_lambda_inside_a_file_error() {
    use crate::mcp::types::DocumentSymbolsParams;

    let source = r#"interface Emit exposes [render] imports []
render = \words ->
    text = words |> format |> format
    format text
merge = \parts, item ->
    when inspect parts item is
        ([.. as prefix, Word a], Word b) ->
            joined = Str.concat a b |> Word
            prefix |> List.append joined
        _ -> List.append parts item

format : Str -> Str
format = \input ->
    Str.trim input
"#;
    with_indexed_files(&[("Emit.roc", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let outline = runtime
            .block_on(server.document_symbols(Parameters(DocumentSymbolsParams {
                path: "Emit.roc".into(),
                ..Default::default()
            })))
            .expect("outline")
            .0;
        assert!(!outline.completeness.complete);
        assert_eq!(outline.completeness.total, None);
        let rows = outline.symbols.iter().map(|s| (s.symbol.as_str(), s.line));
        assert_eq!(
            rows.collect::<Vec<_>>(),
            [("render", 2), ("merge", 5), ("format", 13)]
        );
        let incoming = runtime
            .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                path: Some("Emit.roc".into()),
                line: Some(13),
                column: Some(1),
                ..Default::default()
            })))
            .expect("format callers")
            .0;
        let mut sites = incoming
            .matches
            .iter()
            .map(|row| (row.line, row.call_line))
            .collect::<Vec<_>>();
        sites.sort_unstable();
        assert_eq!(sites, [(2, Some(3)), (2, Some(3)), (2, Some(4))]);
    });
}

#[test]
fn roc_record_builders_call_the_combiner_but_exports_and_values_do_not() {
    let result = "src/Pg/Result.roc";
    let app = "examples/query.roc";
    // Exercise both orders in the per-file call cache: tag pattern first and builder first.
    let source = r#"app [read, write] { pg: "../src/main.roc" }
import pg.Pg.Result
Row : [Entry(U64)]
read : Row -> _
read = |row| match row {
    Entry(n) => { Pg.Result.combine <- x: n, y: Pg.Result.combine }
}
write : Row -> _
write = |row|
    { Pg.Result.combine <-
        x: 1,
        y: match row { Entry(n) => n },
    }
"#;
    let files = [
        ("src/main.roc", "package [Pg.Result] {}\n"),
        (
            result,
            "module [combine]\nmap2 = |a, b, f| f(a, b)\ncombine = map2\n",
        ),
        (app, source),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let references = runtime
            .block_on(server.find_references(Parameters(FindReferencesParams {
                path: Some(result.to_owned()),
                line: Some(3),
                column: Some(1),
                include_definition: Some(false),
                ..Default::default()
            })))
            .expect("uses of combine")
            .0;
        assert_eq!(references.total_matches, 4);
        let incoming = runtime
            .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                path: Some(result.to_owned()),
                line: Some(3),
                column: Some(1),
                ..Default::default()
            })))
            .expect("callers of combine")
            .0;
        assert_eq!(incoming.mode, NavigationMode::Precise);
        assert_eq!(incoming.matches.len(), 2);
        for (caller, line, site) in [("read", 5, 6), ("write", 9, 10)] {
            let outgoing = runtime
                .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                    path: Some(app.to_owned()),
                    line: Some(line),
                    column: Some(1),
                    ..Default::default()
                })))
                .expect("calls in the builder's function")
                .0;
            assert_eq!(outgoing.mode, NavigationMode::Precise);
            assert_eq!(outgoing.matches.len(), 1);
            let call = &outgoing.matches[0];
            assert_eq!((call.path.as_str(), call.line), (result, 3));
            let incoming = incoming
                .matches
                .iter()
                .find(|hit| hit.source_symbol == caller)
                .expect("caller");
            let column = column_of(source, site, "combine <-");
            for hit in [incoming, call] {
                assert_eq!(hit.target_symbol, "combine");
                assert_eq!(hit.call_path.as_deref(), Some(app));
                assert_eq!((hit.call_line, hit.call_column), (Some(site), Some(column)));
                assert_eq!(hit.call_end_column, Some(column + "combine".len()));
            }
        }
    });
}

#[test]
fn roc_builder_suffix_calls_map2_without_taking_over_the_type_name() {
    let source = "Builder := [].{ map2 = |a, b, f| f(a, b) }\n\
                  pair = |a, b| { a, b }.Builder\n\
                  single = |a| { x: a }.Builder\n";
    let path = "Builder.roc";
    with_indexed_files(&[(path, source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let incoming = runtime
            .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                path: Some(path.to_owned()),
                line: Some(1),
                column: Some(column_of(source, 1, "map2")),
                ..Default::default()
            })))
            .expect("implicit calls")
            .0;
        assert_eq!(incoming.matches.len(), 1);
        let call = &incoming.matches[0];
        assert_eq!(call.source_symbol, "pair");
        let dot = column_of(source, 2, ".Builder");
        assert_eq!((call.call_line, call.call_column), (Some(2), Some(dot)));
        assert_eq!(call.call_end_column, Some(dot + 1));
    });
}

#[test]
fn roc_shorthand_search_hits_keep_both_meanings_until_selected() {
    let source = "module [check]\ndescribe : { name : Str } -> Str\ndescribe = |{ name }| name\ncheck = |name| describe({ name })\n";
    with_indexed_files(&[("src/Client.roc", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let hits = runtime
            .block_on(
                server.search_text(Parameters(crate::mcp::types::SearchTextParams {
                    query: "name".into(),
                    ..Default::default()
                })),
            )
            .expect("search for the field and parameter")
            .0;
        for (line, column) in [(3, 15), (4, 27)] {
            let hit = hits
                .matches
                .iter()
                .find(|m| (m.line, m.column) == (line, column))
                .expect("shorthand hit");
            let answer = runtime
                .block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                    target: hit.target_ref.clone(),
                    ..Default::default()
                })))
                .expect("resolve both shorthand meanings")
                .0;
            assert_eq!(
                answer.matches.iter().map(|m| m.line).collect::<Vec<_>>(),
                [2, line]
            );
            for selected in answer.matches {
                let replay = runtime
                    .block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                        target: selected.target_ref,
                        ..Default::default()
                    })))
                    .expect("follow the selected meaning")
                    .0;
                assert_eq!(replay.matches.len(), 1);
                assert_eq!(replay.matches[0].line, selected.line);
            }
        }
    });
}

#[test]
fn impact_bundle_replays_an_unresolved_record_key_without_selecting_its_function() {
    use crate::mcp::types::{
        ImpactSectionExecution, NavigationResolutionSource, NavigationTargetSelectionStatus,
        NextActionTarget, SearchTextParams,
    };

    // A field named `decode` exists, but nothing ties the argument to that record type.
    let source = "module [batch]\nRow : { decode : U64 }\nbatch = |row|\n    { decode: batch_decode } = row\n    batch_decode\n";
    with_indexed_files(&[("src/Client.roc", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let search = runtime
            .block_on(server.search_text(Parameters(SearchTextParams {
                query: "decode: batch_decode".to_owned(),
                ..Default::default()
            })))
            .expect("find the record key")
            .0;
        let params = search
            .recovery
            .next_actions
            .into_iter()
            .find_map(|action| match action.target {
                NextActionTarget::ImpactBundle(params) => Some(params),
                _ => None,
            })
            .expect("the outline contains the match");
        assert_eq!(params.target, search.matches[0].target_ref);
        let impact = runtime
            .block_on(server.impact_bundle(Parameters(params)))
            .expect("an issued coordinate is valid even if the name is unresolved")
            .0;
        let selection = impact.target_selection.expect("target selection");
        assert_eq!(
            selection.resolution_source,
            NavigationResolutionSource::ResultMatch
        );
        assert_eq!(
            selection.status,
            NavigationTargetSelectionStatus::Unresolved
        );
        assert_eq!(impact.symbol, "decode");
        assert_eq!(
            impact.recovery.error_code.as_deref(),
            Some("UNRESOLVED_NAME")
        );
        assert!(impact.recovery.next_actions.iter().any(|action| matches!(
            &action.target, NextActionTarget::SearchText(params) if params.query == "decode"
        )));
        assert!(impact.symbols.is_empty());
        assert!(impact.proof_targets.is_empty());
        assert!(!impact.completeness.complete);
        assert_eq!(impact.sections.len(), 5);
        assert!(impact.sections.iter().all(|section| {
            section.execution == ImpactSectionExecution::NotRunTargetUnresolved
        }));
    });
}
