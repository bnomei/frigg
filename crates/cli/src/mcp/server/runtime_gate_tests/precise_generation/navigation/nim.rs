//! Nim declaration identity and call syntax, including the distinction between generic
//! type arguments, result indexing, and overloaded bracket operators.

use super::*;

#[test]
fn nim_forward_declaration_does_not_hide_the_selected_body() {
    let source = "proc report*(n: int)\nproc emit(n: int) = discard\nproc report*(n: int) =\n  emit(n)\nproc run() = report(1)\n";
    with_indexed_files(&[("log.nim", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let body = runtime
            .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                path: Some("log.nim".into()),
                line: Some(3),
                column: Some(8),
                ..Default::default()
            })))
            .expect("report body")
            .0;
        assert_eq!(body.matches.len(), 1);
        let call = &body.matches[0];
        assert_eq!(
            (call.call_line, call.target_symbol.as_str()),
            (Some(4), "emit")
        );
        for line in [1, 3] {
            let uses = runtime
                .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                    path: Some("log.nim".into()),
                    line: Some(line),
                    column: Some(6),
                    ..Default::default()
                })))
                .expect("shared callers")
                .0;
            assert_eq!(uses.matches.len(), 1);
            assert_eq!(uses.matches[0].call_line, Some(5));
        }
    });
}

#[test]
fn nim_conditional_fields_share_uses_but_keep_their_own_definition_targets() {
    let source = "when defined(linux):
  type Info* = object
    device*: int
else:
  type Info* = object
    device*: int
proc read(info: Info): int = info.device
";
    with_indexed_files(&[("info.nim", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let definition = |params| {
            runtime
                .block_on(server.go_to_definition(Parameters(params)))
                .expect("field definition")
                .0
                .matches
        };
        let rows = definition(GoToDefinitionParams {
            path: Some("info.nim".into()),
            line: Some(7),
            column: Some(column_of(source, 7, "device")),
            ..Default::default()
        });
        assert_eq!(rows.iter().map(|row| row.line).collect::<Vec<_>>(), [3, 6]);
        assert_ne!(rows[0].stable_symbol_id, rows[1].stable_symbol_id);
        for row in rows {
            let selected = definition(GoToDefinitionParams {
                target: row.target_ref,
                ..Default::default()
            });
            assert_eq!(selected.len(), 1);
            assert_eq!(selected[0].line, row.line);
            assert_eq!(selected[0].stable_symbol_id, row.stable_symbol_id);
        }
    });
}

#[test]
fn nim_receiver_calls_are_not_qualified_values_or_field_reads() {
    let tree = "type Node* = ref object
  child*: Node
proc visit*(node: Node): seq[int] =
  for item in node.child.visit:
    discard
  for item in node.visit:
    discard
";
    let app = "import tree as lib
type Box = object
  visit: seq[int]
proc run(node: lib.Node, box: Box): lib.Node =
  let bare = visit
  let qualified = lib.visit
  for item in box.visit:
    discard
  discard lib.visit(node)
  discard node.visit
  result = node
  discard result.visit
";
    with_indexed_files(&[("app.nim", app), ("tree.nim", tree)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let callers = |path: &str, column| {
            let incoming = runtime
                .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                    path: Some(path.to_owned()),
                    line: Some(3),
                    column: Some(column),
                    ..Default::default()
                })))
                .expect("callers of visit")
                .0;
            assert_eq!(incoming.mode, NavigationMode::Precise);
            incoming.matches
        };
        assert!(callers("app.nim", 3).is_empty(), "visit is a field here");
        let routine = callers("tree.nim", 6);
        let calls = routine.iter().map(|call| {
            (
                call.source_symbol.as_str(),
                call.call_line,
                call.call_column,
            )
        });
        assert_eq!(
            calls.collect::<Vec<_>>(),
            [
                ("run", Some(9), Some(15)),
                ("run", Some(10), Some(16)),
                ("run", Some(12), Some(18)),
                ("visit", Some(4), Some(26)),
                ("visit", Some(6), Some(20)),
            ]
        );
        for (path, line, expected) in [("tree.nim", 3, &[4, 6][..]), ("app.nim", 4, &[9, 10, 12])] {
            let outgoing = runtime
                .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                    path: Some(path.to_owned()),
                    line: Some(line),
                    column: Some(6),
                    ..Default::default()
                })))
                .expect("outgoing calls")
                .0;
            assert_eq!(outgoing.mode, NavigationMode::Precise);
            let calls = outgoing
                .matches
                .iter()
                .map(|call| (call.path.as_str(), call.line, call.call_line));
            assert_eq!(
                calls.collect::<Vec<_>>(),
                expected
                    .iter()
                    .map(|&at| ("tree.nim", 3, Some(at)))
                    .collect::<Vec<_>>()
            );
        }
    });
}

#[test]
fn nim_generic_calls_keep_the_selected_routine_separate_from_result_indexing() {
    let ops = "proc split*[T](n: int, keep = true): seq[T] = discard
type Chunk* = object
proc fetch*[T](x: T): Chunk = discard
proc fetch*(x: int): Chunk = discard
proc `[]`*(c: Chunk, i: int): int = i
";
    let app = "import ops
proc read[T](n: int, handlers: seq[proc (x: int)]) =
  let callback = split[int]
  let qualified = ops.split[int]
  handlers[0](n)
  discard split[T](n, false)[0]
  discard ops.split[seq[int]](n)
  discard n.split[:int]()
  discard fetch[int](n)[0]
";
    with_indexed_files(&[("app.nim", app), ("ops.nim", ops)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let incoming = runtime
            .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                path: Some("ops.nim".into()),
                line: Some(1),
                column: Some(6),
                ..Default::default()
            })))
            .expect("callers of split")
            .0;
        assert_eq!(incoming.mode, NavigationMode::Precise);
        let callers = incoming
            .matches
            .iter()
            .map(|call| (call.line, call.call_line));
        assert_eq!(
            callers.collect::<Vec<_>>(),
            [(2, Some(6)), (2, Some(7)), (2, Some(8))]
        );
        let outgoing = runtime
            .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                path: Some("app.nim".into()),
                line: Some(2),
                column: Some(6),
                ..Default::default()
            })))
            .expect("calls in read")
            .0;
        assert_eq!(outgoing.mode, NavigationMode::Precise);
        let calls = outgoing.matches.iter().map(|call| {
            (
                call.target_symbol.as_str(),
                call.line,
                call.call_line,
                call.call_column,
            )
        });
        assert_eq!(
            calls.collect::<Vec<_>>(),
            [
                ("split", 1, Some(6), Some(11)),
                ("split", 1, Some(7), Some(15)),
                ("split", 1, Some(8), Some(13)),
                ("fetch", 3, Some(9), Some(11)),
                ("[]", 5, Some(9), Some(24)),
            ]
        );
    });
}

#[test]
fn nim_command_calls_keep_their_enclosing_routine() {
    let source = "type Row = object
  count: int
proc emit(n: int) = discard
proc alignTable(row: Row) =
  template doCol(c: int): untyped =
    emit c
  let callback = emit
  for c in 0 ..< row.count: doCol c
  if row.count > 0:
    doCol row.count - 1
template `!!`(n: int, msg: string) = discard
proc check(row: Row) =
  if row.count == 0: row.count !! \"empty\"
type Level = range[0 .. 8]
proc convert(n: int): Level =
  let direct: Level = Level(n)
  discard 0.Level
  n.Level
";
    with_indexed_files(&[("table.nim", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        for (caller, from, callee, to, sites) in [
            ("alignTable", 4, "doCol", 5, &[8, 10][..]),
            ("doCol", 5, "emit", 3, &[6]),
            ("check", 12, "!!", 11, &[13]),
            ("convert", 15, "Level", 14, &[16, 17, 18]),
        ] {
            let incoming = runtime
                .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                    path: Some("table.nim".into()),
                    line: Some(to),
                    column: Some(column_of(source, to, callee)),
                    ..Default::default()
                })))
                .expect("command callers")
                .0;
            let outgoing = runtime
                .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                    path: Some("table.nim".into()),
                    line: Some(from),
                    column: Some(column_of(source, from, caller)),
                    ..Default::default()
                })))
                .expect("command callees")
                .0;
            assert_eq!(incoming.mode, NavigationMode::Precise);
            assert_eq!(outgoing.mode, NavigationMode::Precise);
            for (matches, definition) in [(incoming.matches, from), (outgoing.matches, to)] {
                assert_eq!(matches.len(), sites.len(), "{caller} -> {callee}");
                for (call, &line) in matches.iter().zip(sites) {
                    assert_eq!(call.source_symbol, caller);
                    assert_eq!(call.target_symbol, callee);
                    assert_eq!(call.line, definition);
                    assert_eq!(call.call_line, Some(line));
                    let text = source.lines().nth(line - 1).expect("call line");
                    assert_eq!(
                        call.call_column,
                        Some(text.rfind(callee).expect("callee") + 1)
                    );
                }
            }
        }
    });
}

#[test]
fn nim_unused_template_local_target_does_not_borrow_sibling_references() {
    let source = "template unpack(message, name, body) {.dirty.} =
  if message.len > 0:
    let name = message
    body
proc dispatch(message: string) =
  message.unpack(textDoc):
    discard textDoc
  message.unpack(textDoc):
    discard textDoc
  message.unpack(textDoc):
    discard
  message.unpack(textDoc):
    discard textDoc
    discard textDoc
";
    with_indexed_files(&[("app.nim", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let references = |params| {
            let answer = runtime
                .block_on(server.find_references(Parameters(params)))
                .expect("references to a template binding")
                .0;
            assert_eq!(answer.mode, NavigationMode::Precise);
            assert!(answer.completeness.complete);
            assert_eq!(answer.total_matches, answer.matches.len());
            answer
                .matches
                .iter()
                .map(|row| row.line)
                .collect::<Vec<_>>()
        };
        for (line, expected) in [(6, &[7][..]), (8, &[9]), (10, &[]), (12, &[13, 14])] {
            let column = column_of(source, line, "textDoc");
            let definition = runtime
                .block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                    path: Some("app.nim".to_owned()),
                    line: Some(line),
                    column: Some(column),
                    ..Default::default()
                })))
                .expect("select the injected local")
                .0;
            assert_eq!(definition.mode, NavigationMode::Precise);
            let binding = &definition.matches[0];
            assert_eq!((binding.line, binding.column), (line, column));
            let issued = |include_definition| {
                references(FindReferencesParams {
                    target: binding.target_ref.clone(),
                    include_definition: Some(include_definition),
                    ..Default::default()
                })
            };
            assert_eq!(issued(false), expected);
            if expected.is_empty() {
                assert_eq!(issued(true), [line]);
                let direct = references(FindReferencesParams {
                    path: Some("app.nim".to_owned()),
                    line: Some(line),
                    column: Some(column),
                    include_definition: Some(false),
                    ..Default::default()
                });
                assert!(direct.is_empty());
                let impact = runtime
                    .block_on(server.impact_bundle(Parameters(ImpactBundleParams {
                        target: binding.target_ref.clone(),
                        ..Default::default()
                    })))
                    .expect("impact of an unused local")
                    .0;
                assert_eq!(impact.references_mode, NavigationMode::Precise);
                assert!(impact.references_completeness.complete);
                assert!(impact.references.is_empty());
            }
        }
    });
}

#[test]
fn nim_bracket_calls_follow_the_selected_overload_in_both_directions() {
    let slice = "type MSlice* = object
proc `[]`*(ms: MSlice, i: int): char = 'a'
proc `[]=`*(ms: MSlice, i: int, c: char) = discard
proc `[]`*[T, U: Ordinal](ms: MSlice, s: HSlice[T, U]): MSlice = ms
";
    let file = "import mslice
type MFile* = object
  mslc*: MSlice
proc `[]`*[A,B](mf: MFile, s: HSlice[A,B]): MSlice = mf.mslc[s]
proc `[]`*(mf: MFile, i: int): char = mf.mslc[i]
proc `[]=`*(mf: MFile, i: int, c: char) = mf.mslc[i] = c
";
    with_indexed_files(&[("mslice.nim", slice), ("mfile.nim", file)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let hits = runtime
            .block_on(server.search_symbol(Parameters(SearchSymbolParams {
                query: "[]".to_owned(),
                ..Default::default()
            })))
            .expect("bracket operators")
            .0
            .matches;
        let operator = |path: &str, line| {
            hits.iter()
                .find(|hit| hit.path == path && hit.line == line)
                .expect("operator at line")
                .target_ref
                .clone()
        };
        for (from, to, site) in [(4, 4, "[s]"), (5, 2, "[i]"), (6, 3, "[i]")] {
            let outgoing = runtime
                .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                    target: operator("mfile.nim", from),
                    ..Default::default()
                })))
                .expect("bracket callee")
                .0;
            let incoming = runtime
                .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                    target: operator("mslice.nim", to),
                    ..Default::default()
                })))
                .expect("bracket caller")
                .0;
            assert_eq!(outgoing.mode, NavigationMode::Precise);
            assert_eq!(incoming.mode, NavigationMode::Precise);
            let column = column_of(file, from, site);
            for (matches, path, line) in [
                (outgoing.matches, "mslice.nim", to),
                (incoming.matches, "mfile.nim", from),
            ] {
                assert_eq!(matches.len(), 1, "{from} -> {to}");
                let call = &matches[0];
                assert_eq!((call.path.as_str(), call.line), (path, line));
                assert_eq!(
                    (call.call_line, call.call_column),
                    (Some(from), Some(column))
                );
                assert_eq!(call.call_end_column, Some(column + 1));
            }
        }
    });
}

#[test]
fn nim_operator_search_targets_keep_their_own_overload() {
    let source = concat!(
        "type TagRef = object\n",
        "type Node = object\n",
        "func `$`*(self: TagRef): string = \"tag\"\n",
        "func `$`*(self: Node): string = \"node\"\n",
        "func show(self: TagRef): string = $self\n",
        "func show(self: Node): string = $self\n",
        "proc `:=`*(x: var int, y: int): int = y\n",
        "proc assign(x: var int): int = x := 1\n",
    );
    with_indexed_files(&[("tag.nim", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime should start");
        let outgoing = runtime
            .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                symbol: Some("assign".to_owned()),
                ..Default::default()
            })))
            .expect("assignment operator")
            .0;
        assert_eq!(outgoing.matches.len(), 1);
        assert_eq!(outgoing.matches[0].target_symbol, ":=");
        let search = SearchSymbolParams {
            query: "$".to_owned(),
            path_regex: Some("^tag[.]nim$".to_owned()),
            ..Default::default()
        };
        let hits = runtime
            .block_on(server.search_symbol(Parameters(search)))
            .expect("search operator overloads")
            .0
            .matches;
        assert_eq!(hits.len(), 2);
        for hit in hits {
            assert_eq!((hit.symbol.as_str(), hit.column), ("`$`", Some(1)));
            let params = FindReferencesParams {
                target: hit.target_ref.clone(),
                include_definition: Some(false),
                ..Default::default()
            };
            let references = runtime
                .block_on(server.find_references(Parameters(params)))
                .expect("follow operator target")
                .0
                .matches;
            assert_eq!(references.len(), 1);
            assert_eq!(references[0].line, hit.line + 2);
            assert_eq!(references[0].precision.as_deref(), Some("precise"));
            let params = GoToDefinitionParams {
                target: hit.target_ref,
                ..Default::default()
            };
            let definitions = runtime
                .block_on(server.go_to_definition(Parameters(params)))
                .expect("locate operator name")
                .0
                .matches;
            assert_eq!(definitions.len(), 1);
            assert_eq!((definitions[0].line, definitions[0].column), (hit.line, 7));
            assert_eq!(definitions[0].precision.as_deref(), Some("precise"));
        }
    });
}
