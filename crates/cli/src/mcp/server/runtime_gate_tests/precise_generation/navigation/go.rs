//! Go call hierarchy and reference coverage across build variants, interface dispatch,
//! and expressions that look like calls but only name a type or function value.

use super::*;

#[test]
fn go_build_coverage_applies_only_to_the_alternate_declaration() {
    let files = [
        ("go.mod", "module example.org/app\n"),
        ("notify_linux.go", "package app\nfunc Stop() {}\n"),
        ("notify_windows.go", "package app\nfunc Stop() {}\n"),
        ("notify.go", "package app\nfunc run() { Stop() }\n"),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime should start");
        for (path, mode, uses) in [
            ("notify_linux.go", NavigationMode::Precise, 1),
            ("notify_windows.go", NavigationMode::PrecisePartial, 0),
        ] {
            let references = runtime
                .block_on(server.find_references(Parameters(FindReferencesParams {
                    path: Some(path.to_owned()),
                    line: Some(2),
                    column: Some(6),
                    include_definition: Some(false),
                    ..Default::default()
                })))
                .expect("follow build-specific declaration")
                .0;
            assert_eq!(references.mode, mode, "{path}");
            assert_eq!(references.total_matches, uses, "{path}");
            if mode == NavigationMode::PrecisePartial {
                let callers = runtime
                    .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                        path: Some(path.to_owned()),
                        line: Some(2),
                        column: Some(6),
                        ..Default::default()
                    })))
                    .expect("callers on an alternate platform")
                    .0;
                for answer in [json!(references), json!(callers)] {
                    assert_eq!(answer["zero_hit_reason"], "query_miss");
                    let retry = answer["next_actions"]
                        .as_array()
                        .expect("follow-ups")
                        .iter()
                        .find(|action| action["tool"] == "search_text")
                        .expect("exact search");
                    assert_eq!(retry["arguments"]["query"], "Stop");
                    assert!(retry["arguments"]["path_regex"].is_null());
                }
            }
        }
    });
}

#[test]
fn go_incoming_calls_keeps_interface_callers_separate() {
    let source = concat!(
        "package app\n",
        "type service struct{}\n",
        "func (*service) Write() {}\n",
        "func (*service) Extract() {}\n",
        "func (*service) Print() {}\n",
        "func (*service) Close() {}\n",
        "func (*service) Save(int) {}\n",
        "type Parser interface { Extract() }\n",
        "func parse(p Parser) { p.Extract() }\n",
        "func direct(s *service) { s.Print() }\n",
    );
    let web = concat!(
        "package web\n",
        "type Exporter interface {\n",
        "\tWrite()\n",
        "\tPrint()\n",
        "}\n",
        "func download(e Exporter) { e.Write(); e.Print() }\n",
        "type Reset interface { Close() }\n",
        "type Shutdown interface { Close() }\n",
        "type Saver interface { Save(string) }\n",
    );
    let files = [
        ("go.mod", "module example.org/app\n"),
        ("service.go", source),
        ("web/port.go", web),
        (
            "service_test.go",
            "package app\nfunc check(s *service) { s.Write(); s.Print() }\n",
        ),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let call = |params| {
            runtime
                .block_on(server.incoming_calls(Parameters(params)))
                .expect("incoming calls")
                .0
        };
        let at = |line, name: &str| IncomingCallsParams {
            path: Some("service.go".to_owned()),
            line: Some(line),
            column: Some(column_of(source, line, name)),
            ..Default::default()
        };
        let repo = server.known_workspaces().remove(0).repository_id;
        for (line, name, path, declaration, column, site) in [
            (3, "Write", "web/port.go", 3, 2, 6),
            (
                4,
                "Extract",
                "service.go",
                8,
                column_of(source, 8, "Extract"),
                9,
            ),
        ] {
            let direct = call(at(line, name));
            let answer = json!(direct);
            let actions = answer["next_actions"].as_array().expect("follow-ups");
            if name == "Write" {
                assert_eq!(direct.completeness.total, Some(1));
                assert_eq!(direct.matches[0].path, "service_test.go");
                assert!(actions.iter().any(|a| a["tool"] == "go_to_definition"));
            } else {
                assert!(direct.matches.is_empty());
                assert_eq!(direct.completeness.total, Some(0));
                assert_eq!(answer["zero_hit_reason"], "indexed_search_complete");
                assert!(actions.iter().any(|a| a["tool"] == "search_text"));
            }
            let mut follow = actions.iter().filter(|a| a["tool"] == "incoming_calls");
            let action = follow.next().expect("separate interface query");
            assert!(follow.next().is_none());
            let args = &action["arguments"];
            assert_eq!(args["repository_id"], repo);
            assert_eq!(args["path"], path);
            assert_eq!(args["line"], declaration);
            assert_eq!(args["column"], column);
            assert!(args["symbol"].is_null() && args["target"].is_null());
            let replay = call(serde_json::from_value(args.clone()).expect("runnable arguments"));
            assert_eq!(replay.completeness.total, Some(1));
            assert_eq!(replay.matches[0].path, path);
            assert_eq!(replay.matches[0].call_line, Some(site));
        }

        // The second page has only tests, but the first contains a production caller.
        let mut print = at(5, "Print");
        print.limit = Some(1);
        let first = call(print.clone());
        assert_eq!(first.matches[0].path, "service.go");
        print.continuation = first.completeness.continuation.clone();
        let second = call(print);
        assert_eq!(second.matches[0].path, "service_test.go");
        // Two proven contracts, or only a same-named method with the wrong signature.
        for answer in [first, second, call(at(6, "Close")), call(at(7, "Save"))] {
            assert!(
                !answer
                    .recovery
                    .next_actions
                    .iter()
                    .any(|action| action.target.tool_name() == "incoming_calls")
            );
        }
    });
}

#[test]
fn go_missing_embed_limits_only_compatible_implementation_queries() {
    let source = concat!(
        "package app\n",
        "import \"context\"\n",
        "type LifecycleStream interface {\n",
        "    Context() context.Context\n",
        "    AddCleanup(func())\n",
        "}\n",
        "type Audio interface { LifecycleStream; Recv() }\n",
        "type WatchDog interface { TrackRequest(string) func() }\n",
        "type Counting interface { AddCleanup(int); Count() }\n",
        "type Flushing interface { AddCleanup(func()); Flush() }\n",
        "type Stream struct{}\n",
        "func (*Stream) Context() context.Context { return nil }\n",
        "func (*Stream) AddCleanup(func()) {}\n",
        "func (*Stream) TrackRequest(string) func() { return nil }\n",
        "func (*Stream) Flush() {}\n",
        "type Counter struct{}\n",
        "func (*Counter) AddCleanup(int) {}\n",
        "func (*Counter) Count() {}\n",
        "func attach(s LifecycleStream) { s.AddCleanup(func(){}) }\n",
    );
    let wrapper = concat!(
        "package app\n",
        "import pb \"example.org/app/proto\"\n",
        "type wrapped struct { pb.GeneratedStream; Flush int }\n",
        "func (*wrapped) AddCleanup(func()) {}\n",
    );
    let files = [
        ("go.mod", "module example.org/app\n"),
        ("stream.go", source),
        ("wrapper.go", wrapper),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        for (line, name, mode, expected) in [
            (
                3,
                "LifecycleStream",
                NavigationMode::PrecisePartial,
                &[7, 11][..],
            ),
            (5, "AddCleanup", NavigationMode::PrecisePartial, &[13]),
            (8, "TrackRequest", NavigationMode::Precise, &[14]),
            // A conflicting signature and a direct field both rule out promotion.
            (9, "AddCleanup", NavigationMode::Precise, &[17]),
            (10, "Flushing", NavigationMode::Precise, &[11]),
        ] {
            let found = runtime
                .block_on(
                    server.find_implementations(Parameters(FindImplementationsParams {
                        path: Some("stream.go".to_owned()),
                        line: Some(line),
                        column: Some(column_of(source, line, name)),
                        ..Default::default()
                    })),
                )
                .expect("implementations")
                .0;
            assert_eq!(found.mode, mode, "line {line}");
            assert_eq!(found.completeness.complete, mode == NavigationMode::Precise);
            let mut lines = found.matches.iter().map(|row| row.line).collect::<Vec<_>>();
            lines.sort_unstable();
            assert_eq!(lines, expected, "line {line}");
        }
        let references = runtime
            .block_on(server.find_references(Parameters(FindReferencesParams {
                path: Some("stream.go".to_owned()),
                line: Some(5),
                column: Some(column_of(source, 5, "AddCleanup")),
                include_definition: Some(false),
                ..Default::default()
            })))
            .expect("uses of the interface method")
            .0;
        assert_eq!(references.mode, NavigationMode::Precise);
        assert_eq!(references.total_matches, 1);
        assert_eq!(references.matches[0].line, 19);
    });
}

#[test]
fn go_jump_labels_are_distinct_from_local_variables() {
    let source = concat!(
        "package app\n",
        "func run(count int) {\n",
        "nextStart:\n",
        "\tfor offset := range count {\n",
        "\t\tif offset == 0 {\n",
        "\t\t\tcontinue nextStart\n",
        "\t\t}\n",
        "\t\tnextStart := offset\n",
        "\t\tif nextStart < 2 {\n",
        "\t\t\tcontinue nextStart\n",
        "\t\t}\n",
        "\t}\n",
        "}\n",
    );
    let files = [("go.mod", "module example.org/app\n"), ("port.go", source)];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        for (line, name, at, kind) in [
            (6, "nextStart", (3, 1), "label"),
            (10, "nextStart", (3, 1), "label"),
            (8, "offset", (4, 6), "variable"),
            (9, "nextStart", (8, 3), "variable"),
        ] {
            let cursor =
                json!({"path": "port.go", "line": line, "column": column_of(source, line, name)});
            let definition = serde_json::from_value(cursor.clone()).expect("definition params");
            let declaration = serde_json::from_value(cursor).expect("declaration params");
            let def = runtime
                .block_on(server.go_to_definition(Parameters(definition)))
                .expect("definition");
            let decl = runtime
                .block_on(server.find_declarations(Parameters(declaration)))
                .expect("declaration");
            for rows in [def.0.matches, decl.0.matches] {
                assert_eq!(rows.len(), 1, "line {line}");
                let row = &rows[0];
                assert_eq!(row.precision.as_deref(), Some("precise"));
                assert_eq!(row.symbol, name);
                assert_eq!((row.line, row.column), at);
                assert_eq!(row.kind.as_deref(), Some(kind), "line {line}");
            }
        }
    });
}

#[test]
fn go_conversions_are_references_but_not_calls() {
    let source = concat!(
        "package app\n",
        "type Key string\n",
        "type Label = string\n",
        "type Envelope struct{ Type string }\n",
        "type Value interface{}\n",
        "func decodeConfigurerJSON[K ~string](raw struct{ Type string }, newConfigurer func(K) string) Value {\n",
        "\tenv := Envelope(raw)\n",
        "\tconfigurer := newConfigurer(K(env.Type))\n",
        "\tformat := func(key Key) Label { return Label(key) }\n",
        "\treturn Value(format(Key(configurer)))\n",
        "}\n",
    );
    let files = [
        ("go.mod", "module example.org/app\n"),
        ("decode.go", source),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime should start");
        for (name, kind) in [("Key", "type"), ("Label", "type_alias")] {
            let symbols = runtime
                .block_on(server.search_symbol(Parameters(SearchSymbolParams {
                    query: name.to_owned(),
                    ..Default::default()
                })))
                .expect("search for a conversion type")
                .0;
            let hit = &symbols.matches[0];
            assert_eq!(hit.kind, kind);
            let definition = runtime
                .block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                    target: hit.target_ref.clone(),
                    ..Default::default()
                })))
                .expect("follow a conversion type")
                .0;
            assert_eq!(definition.matches[0].kind.as_deref(), Some(kind));
        }
        let definition = runtime
            .block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                path: Some("decode.go".to_owned()),
                line: Some(8),
                column: Some(30),
                ..Default::default()
            })))
            .expect("resolve the conversion type")
            .0;
        let k = &definition.matches[0];
        assert_eq!(k.kind.as_deref(), Some("type_parameter"));
        assert_eq!((k.line, k.column), (6, 27));
        let references = runtime
            .block_on(server.find_references(Parameters(FindReferencesParams {
                target: k.target_ref.clone(),
                include_definition: Some(false),
                ..Default::default()
            })))
            .expect("find uses of K")
            .0;
        assert!(
            references
                .matches
                .iter()
                .any(|r| (r.line, r.column) == (8, 30))
        );
        for params in [
            IncomingCallsParams {
                path: Some("decode.go".to_owned()),
                line: Some(6),
                column: Some(27),
                symbol: Some("K".to_owned()),
                ..Default::default()
            },
            IncomingCallsParams {
                target: k.target_ref.clone(),
                ..Default::default()
            },
        ] {
            let incoming = runtime
                .block_on(server.incoming_calls(Parameters(params)))
                .expect("inspect callers of K")
                .0;
            assert_eq!(incoming.mode, NavigationMode::Precise);
            assert!(incoming.completeness.complete);
            assert!(incoming.matches.is_empty());
        }
        let outgoing = runtime
            .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                path: Some("decode.go".to_owned()),
                line: Some(6),
                column: Some(6),
                ..Default::default()
            })))
            .expect("inspect calls in decodeConfigurerJSON")
            .0;
        let calls = outgoing.matches.iter().map(|call| {
            (
                call.target_symbol.as_str(),
                call.call_line,
                call.call_column,
            )
        });
        assert_eq!(
            calls.collect::<Vec<_>>(),
            [
                ("newConfigurer", Some(8), Some(16)),
                ("format", Some(10), Some(15))
            ]
        );
    });
}

#[test]
fn go_instantiated_functions_are_calls_only_when_invoked() {
    let source = concat!(
        "package app\n",
        "type TCPGroup struct{}\n",
        "type Registry[T any] []T\n",
        "func newGroupRegistry[T any](items ...T) Registry[T] { return items }\n",
        "func run(handlers []func(), i int) {\n",
        "\t_, _ = newGroupRegistry[*TCPGroup], newGroupRegistry[*TCPGroup]()\n",
        "\t_ = newGroupRegistry[Registry[*TCPGroup]](nil)\n",
        "\t_ = newGroupRegistry[\n",
        "\t\t[]*TCPGroup,\n",
        "\t]()\n",
        "\t_ = newGroupRegistry[*TCPGroup]\n",
        "\t(newGroupRegistry[*TCPGroup])()\n",
        "\t_ = Registry[*TCPGroup](nil)\n",
        "\thandlers[i]()\n",
        "}\n",
    );
    let files = [("go.mod", "module example.org/app\n"), ("group.go", source)];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let references = runtime
            .block_on(server.find_references(Parameters(FindReferencesParams {
                path: Some("group.go".to_owned()),
                line: Some(4),
                column: Some(6),
                include_definition: Some(false),
                ..Default::default()
            })))
            .expect("uses of newGroupRegistry")
            .0;
        assert_eq!(references.total_matches, 6);
        let incoming = runtime
            .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                path: Some("group.go".to_owned()),
                line: Some(4),
                column: Some(6),
                ..Default::default()
            })))
            .expect("callers of newGroupRegistry")
            .0;
        let outgoing = runtime
            .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                path: Some("group.go".to_owned()),
                line: Some(5),
                column: Some(6),
                ..Default::default()
            })))
            .expect("calls in run")
            .0;
        assert_eq!(incoming.mode, NavigationMode::Precise);
        assert!(incoming.completeness.complete);
        assert_eq!(outgoing.mode, NavigationMode::Precise);
        for calls in [incoming.matches, outgoing.matches] {
            let sites = calls.iter().map(|call| {
                (
                    call.target_symbol.as_str(),
                    call.call_line,
                    call.call_column,
                )
            });
            assert_eq!(
                sites.collect::<Vec<_>>(),
                [
                    ("newGroupRegistry", Some(6), Some(38)),
                    ("newGroupRegistry", Some(7), Some(6)),
                    ("newGroupRegistry", Some(8), Some(6)),
                    ("newGroupRegistry", Some(12), Some(3)),
                ]
            );
        }
    });
}
