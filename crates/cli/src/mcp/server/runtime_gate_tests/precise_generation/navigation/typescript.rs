//! TypeScript and TSX call ownership across callbacks, object properties, and overloads.

use super::*;

#[test]
fn recursion_is_a_call_in_both_directions_but_passing_a_function_is_not() {
    let source =
        "function visit(n: number): void {\n  const callback = visit;\n  if (n) visit(n - 1);\n}\n";
    with_indexed_files(&[("tree.ts", source)], |server| {
        let target = json!({"path":"tree.ts", "line":1, "column":10});
        for (tool, answer) in navigation_answers(server, &target) {
            if matches!(tool, "incoming_calls" | "outgoing_calls") {
                assert_eq!(answer["completeness"]["total"], 1, "{tool}");
                assert_eq!(answer["matches"][0]["call_line"], 3, "{tool}");
            }
        }
    });
}

#[test]
fn reference_pages_keep_production_uses_ahead_of_colocated_tests() {
    let files = [
        ("src/widget.ts", "export function draw() {}"),
        (
            "src/widget.test.ts",
            "import { draw } from './widget';\ndraw();",
        ),
        ("src/window.ts", "import { draw } from './widget';\ndraw();"),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let mut params = FindReferencesParams {
            path: Some("src/widget.ts".into()),
            line: Some(1),
            column: Some(17),
            include_definition: Some(false),
            limit: Some(2),
            ..Default::default()
        };
        for path in ["src/window.ts", "src/widget.test.ts"] {
            let page = runtime
                .block_on(server.find_references(Parameters(params.clone())))
                .expect("reference page")
                .0;
            assert_eq!(page.completeness.total, Some(4));
            let sites = page
                .matches
                .iter()
                .map(|m| (m.path.as_str(), m.line))
                .collect::<Vec<_>>();
            assert_eq!(sites, [(path, 1), (path, 2)]);
            params.continuation = page.completeness.continuation;
        }
        assert!(params.continuation.is_none());
        let mut callers = IncomingCallsParams {
            path: params.path,
            line: params.line,
            column: params.column,
            limit: Some(1),
            ..Default::default()
        };
        for path in ["src/window.ts", "src/widget.test.ts"] {
            let page = runtime
                .block_on(server.incoming_calls(Parameters(callers.clone())))
                .expect("caller page")
                .0;
            assert_eq!(page.completeness.total, Some(2));
            assert_eq!(page.matches.len(), 1);
            assert_eq!(page.matches[0].call_path.as_deref(), Some(path));
            callers.continuation = page.completeness.continuation;
        }
        assert!(callers.continuation.is_none());
    });
}

#[test]
fn typescript_module_outlines_own_calls_in_both_directions() {
    use crate::mcp::types::DocumentSymbolsParams;

    let source = concat!(
        "export let resolveSync: () => void = () => { processResolve(); };\n",
        "function processResolve() {}\n",
    );
    for path in ["loader.mts", "index.cts"] {
        with_indexed_files(&[(path, source)], |server| {
            let runtime = tokio::runtime::Runtime::new().expect("runtime");
            let outline = runtime
                .block_on(server.document_symbols(Parameters(DocumentSymbolsParams {
                    path: path.into(),
                    ..Default::default()
                })))
                .expect("TypeScript module outline")
                .0;
            assert_eq!(outline.symbols[0].symbol, "resolveSync");
            assert_eq!(outline.symbols[1].symbol, "processResolve");
            let hits = runtime
                .block_on(server.search_symbol(Parameters(SearchSymbolParams {
                    query: "resolveSync".into(),
                    ..Default::default()
                })))
                .expect("arrow binding")
                .0;
            assert_eq!(hits.matches.len(), 1);
            let calls = runtime
                .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                    target: hits.matches[0].target_ref.clone(),
                    ..Default::default()
                })))
                .expect("calls in the arrow")
                .0;
            assert_eq!(calls.matches.len(), 1);
            assert_eq!(calls.matches[0].target_symbol, "processResolve");
            let callers = runtime
                .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                    target: outline.symbols[1].target_ref.clone(),
                    ..Default::default()
                })))
                .expect("callers of the helper")
                .0;
            assert_eq!(callers.matches.len(), 1);
            assert_eq!(callers.matches[0].source_symbol, "resolveSync");
        });
    }
}

#[test]
fn typescript_symbol_method_owns_calls_but_not_object_callbacks() {
    let path = "instrumentation.ts";
    let source = "export class Instrumentation implements Disposable {
  constructor(private shouldReport = true) { this.report() }
  track() {
    return {
      [Symbol.dispose]: () => this.report(),
      [Symbol.asyncDispose]: () => this.report(),
    }
  }
  report() {}
  [Symbol.dispose]() {
    this.shouldReport && this.report()
  }
}
class Dynamic {
  [Symbol.for('dispose')]() {}
  [Symbol.dispose.description]() {}
}";
    with_indexed_files(&[(path, source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let callers = runtime
            .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                path: Some(path.into()),
                line: Some(9),
                column: Some(3),
                ..Default::default()
            })))
            .expect("report callers")
            .0;
        let owners = callers.matches.iter().map(|m| {
            let callback = m.enclosing_anonymous_callback.map(|site| site.line);
            (m.source_symbol.as_str(), m.line, m.call_line, callback)
        });
        assert_eq!(
            owners.collect::<Vec<_>>(),
            [
                ("constructor", 2, Some(2), None),
                ("track", 3, Some(5), Some(5)),
                ("track", 3, Some(6), Some(6)),
                ("[Symbol.dispose]", 10, Some(11), None),
            ]
        );

        let at = |line, column| OutgoingCallsParams {
            path: Some(path.into()),
            line: Some(line),
            column: Some(column),
            ..Default::default()
        };
        let outgoing = |params| {
            runtime
                .block_on(server.outgoing_calls(Parameters(params)))
                .expect("outgoing calls")
                .0
                .matches
        };
        assert!(outgoing(at(1, 14)).is_empty());
        let mut targets = vec![at(10, 3)];
        for query in ["dispose", "[Symbol.dispose]"] {
            let hits = runtime
                .block_on(server.search_symbol(Parameters(SearchSymbolParams {
                    query: query.into(),
                    ..Default::default()
                })))
                .expect("method outline")
                .0;
            assert_eq!(hits.matches.len(), 1);
            let hit = &hits.matches[0];
            assert_eq!(hit.symbol, "[Symbol.dispose]");
            assert_eq!(
                (hit.kind.as_str(), hit.line, hit.column),
                ("method", 10, Some(3))
            );
            assert_eq!(
                hit.stable_symbol_id,
                callers.matches[3].source_stable_symbol_id
            );
            targets.push(OutgoingCallsParams {
                target: hit.target_ref.clone(),
                ..Default::default()
            });
        }
        for target in targets {
            let calls = outgoing(target);
            assert_eq!(calls.len(), 1);
            let call = &calls[0];
            assert_eq!(
                (call.target_symbol.as_str(), call.line, call.column),
                ("report", 9, 3)
            );
            assert_eq!((call.call_line, call.call_column), (Some(11), Some(31)));
        }
    });
}

#[test]
fn typescript_named_arrows_own_their_nested_calls() {
    let source = concat!(
        "function stop() {}\n",
        "function run() {\n",
        "  const restart = async () => {\n",
        "    stop();\n",
        "  };\n",
        "  restart();\n",
        "  stop();\n",
        "  return { restart, action: () => {\n",
        "    stop();\n",
        "  } };\n",
        "}\n",
        "function wrap() {\n",
        "  return function named() { stop(); };\n",
        "}\n",
    );
    with_indexed_files(&[("app.ts", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let callers = runtime
            .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                symbol: Some("stop".to_owned()),
                ..Default::default()
            })))
            .expect("callers")
            .0;
        let sites = callers
            .matches
            .iter()
            .map(|m| (m.call_line, m.source_symbol.as_str()))
            .collect::<BTreeMap<_, _>>();
        assert_eq!(
            sites,
            BTreeMap::from([
                (Some(4), "restart"),
                (Some(7), "run"),
                (Some(9), "action"),
                (Some(13), "named")
            ])
        );
        let outer = runtime
            .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                symbol: Some("wrap".into()),
                ..Default::default()
            })))
            .expect("the wrapper returns the function without calling it")
            .0;
        assert!(outer.matches.is_empty());
        let actions = runtime
            .block_on(server.search_symbol(Parameters(SearchSymbolParams {
                query: "action".into(),
                ..Default::default()
            })))
            .expect("object action")
            .0;
        assert_eq!(actions.matches.len(), 1);
        let calls = runtime
            .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                target: actions.matches[0].target_ref.clone(),
                ..Default::default()
            })))
            .expect("calls in the object action")
            .0;
        assert_eq!(calls.matches.len(), 1);
        assert_eq!(calls.matches[0].call_line, Some(9));
        assert!(calls.matches[0].enclosing_anonymous_callback.is_none());
        let inner = runtime
            .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                path: Some("app.ts".to_owned()),
                line: Some(3),
                column: Some(9),
                ..Default::default()
            })))
            .expect("calls in arrow")
            .0;
        assert_eq!(inner.matches.len(), 1);
        assert_eq!(inner.matches[0].call_line, Some(4));
        let definition = runtime
            .block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                path: Some("app.ts".to_owned()),
                line: Some(6),
                column: Some(3),
                ..Default::default()
            })))
            .expect("arrow definition")
            .0;
        let followed = runtime
            .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                target: definition.matches[0].target_ref.clone(),
                ..Default::default()
            })))
            .expect("follow arrow definition")
            .0;
        assert_eq!(followed.matches.len(), 1);
        assert_eq!(followed.matches[0].call_line, Some(4));
    });
}

#[test]
fn typescript_deferred_functions_own_calls_but_memoized_values_do_not() {
    let source = concat!(
        "import React, { useCallback, useMemo } from 'react';\n",
        "function useTextBuffer() {\n",
        "  const newline = useCallback((): void => {}, []);\n",
        "  const handleInput = useCallback(\n",
        "    (key: string) => {\n",
        "      if (key === 'return') newline();\n",
        "      else newline();\n",
        "    }, [newline]);\n",
        "  const enter = React.useCallback(function () { newline(); }, [newline]);\n",
        "  const result = useMemo(() => newline(), [newline]);\n",
        "  const buffer = { submit: enter };\n",
        "  buffer.submit = () => {\n",
        "    newline();\n",
        "  };\n",
        "  return { handleInput, enter, result };\n",
        "}\n",
        "function bind(value: { flush(): void; reset(): void }) {}\n",
        "bind({\n",
        "  async flush() { newlineAtEnd(); },\n",
        "  reset() { newlineAtEnd(); }\n",
        "});\n",
        "function newlineAtEnd() {}\n",
    );
    with_indexed_files(&[("buffer.ts", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let callers = runtime
            .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                path: Some("buffer.ts".to_owned()),
                line: Some(3),
                column: Some(9),
                ..Default::default()
            })))
            .expect("callers of newline")
            .0;
        let sites = callers
            .matches
            .iter()
            .map(|m| (m.call_line, (m.source_symbol.as_str(), m.line)))
            .collect::<BTreeMap<_, _>>();
        assert_eq!(
            sites,
            BTreeMap::from([
                (Some(6), ("handleInput", 4)),
                (Some(7), ("handleInput", 4)),
                (Some(9), ("enter", 9)),
                (Some(10), ("useTextBuffer", 2)),
                (Some(13), ("submit", 12)),
            ])
        );
        let assigned = callers
            .matches
            .iter()
            .find(|caller| caller.source_symbol == "submit")
            .expect("assigned callback");
        let calls = runtime
            .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                target: assigned.target_ref.clone(),
                ..Default::default()
            })))
            .expect("follow the callback, not the original method")
            .0;
        assert_eq!(calls.matches.len(), 1);
        assert_eq!(calls.matches[0].target_symbol, "newline");
        assert_eq!(calls.matches[0].call_line, Some(13));
        let callers = runtime
            .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                symbol: Some("newlineAtEnd".into()),
                ..Default::default()
            })))
            .expect("callers inside contextual methods")
            .0;
        assert_eq!(callers.matches.len(), 2);
        for caller in callers.matches {
            let calls = runtime
                .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                    target: caller.target_ref,
                    ..Default::default()
                })))
                .expect("follow the method body")
                .0;
            assert_eq!(calls.matches.len(), 1, "{}", caller.source_symbol);
            assert_eq!(calls.matches[0].call_line, caller.call_line);
        }
    });
}

#[test]
fn tsx_search_tag_targets_resolve_to_the_component() {
    let source = "function Row() { return null }\nfunction Menu() { return <Row /> }\n";
    with_indexed_files(&[("menu.tsx", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let hit = runtime
            .block_on(
                server.search_text(Parameters(crate::mcp::types::SearchTextParams {
                    query: "<Row".into(),
                    ..Default::default()
                })),
            )
            .expect("opening tag")
            .0
            .matches
            .remove(0);
        assert_eq!(hit.column, column_of(source, 2, "<Row"));
        let answer = runtime
            .block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                target: hit.target_ref,
                ..Default::default()
            })))
            .expect("follow component")
            .0;
        assert_eq!(answer.matches[0].symbol, "Row");
        assert_eq!(answer.matches[0].line, 1);
    });
}

#[test]
fn typescript_literals_and_switch_labels_do_not_select_a_namesake_or_the_enclosing_method() {
    let source = concat!(
        "const user = 1;\n",
        "function emit(name: string) {}\n",
        "function save() { emit('user-saved'); }\n",
        "function handle(op: string) { switch (op) { case 'in': save(); break; default: break; } }\n",
        "function walk() { outer: while (true) { continue outer; } }\n",
        "enum Action { Continue, Break }\n",
    );
    with_indexed_files(&[("app.ts", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        for (line, query) in [
            (3, "user-saved"),
            (4, "case 'in'"),
            (4, "default:"),
            (4, "break;"),
            (5, "continue outer"),
        ] {
            let hits = runtime
                .block_on(
                    server.search_text(Parameters(crate::mcp::types::SearchTextParams {
                        query: query.into(),
                        ..Default::default()
                    })),
                )
                .expect("search")
                .0;
            for question in [
                json!({"target": hits.matches[0].target_ref}),
                json!({"path":"app.ts", "line":line, "column":column_of(source,line,query)}),
            ] {
                for (tool, answer) in navigation_answers(server, &question) {
                    assert_eq!(
                        answer["target_selection"]["status"], "unresolved",
                        "{tool}: {query}"
                    );
                    assert_eq!(answer["matches"], json!([]), "{tool}: {query}");
                }
            }
        }
    });
}

#[test]
fn typescript_union_keys_offer_only_compatible_property_declarations() {
    let source = concat!(
        "interface Grep { matches: string[]; payload?: string }\n",
        "interface List { files: string[]; payload?: string }\n",
        "interface Read { files: string[]; payload?: string; include?: string[] }\n",
        "const result: Grep | List | Read = { files: [], payload: 'ok' };\n",
    );
    with_indexed_files(&[("app.ts", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let hits = runtime
            .block_on(
                server.search_text(Parameters(crate::mcp::types::SearchTextParams {
                    query: "payload:".to_owned(),
                    ..Default::default()
                })),
            )
            .expect("search contextual key")
            .0;
        for question in [
            json!({"target": hits.matches[0].target_ref}),
            json!({"path":"app.ts", "line":4, "column":column_of(source,4,"payload")}),
        ] {
            for (tool, answer) in navigation_answers(server, &question) {
                let selection = &answer["target_selection"];
                assert_eq!(
                    selection["status"], "disambiguation_required",
                    "{tool} {question}"
                );
                assert_eq!(selection["candidate_count"], 2, "{tool}");
                assert!(selection["selected_stable_symbol_id"].is_null());
                let mut lines = selection["candidates"]
                    .as_array()
                    .expect("choices")
                    .iter()
                    .map(|c| c["line"].as_u64())
                    .collect::<Vec<_>>();
                lines.sort_unstable();
                assert_eq!(lines, [Some(2), Some(3)], "{tool}");
            }
        }
    });
}

#[test]
fn typescript_returned_shorthand_calls_reach_the_arrow_without_merging_properties() {
    let hook = "export const useCopy = () => {
  const load = () => {};
  const reset = () => {};
  return { load, reset, busy: false };
};
export const other = () => {
  const load = () => {};
  return { load };
};";
    let editor = "import { useCopy, other } from './hook';
export function Editor() {
  const copy = useCopy();
  const read = copy.load;
  if (copy.busy) return;
  [1].forEach(() => {
    copy.reset();
    copy.load();
    copy.reset();
  });
  const { reset: clear } = useCopy();
  [2].forEach(() => clear());
}
function changed(flag: boolean) {
  const written = useCopy();
  written.load = () => {};
  written.load();
  const escaped = useCopy();
  const alias = escaped;
  alias.load = () => {};
  escaped.load();
  const ambiguous = flag ? useCopy() : other();
  ambiguous.load();
  let rebound = useCopy();
  rebound = { ...rebound, load: () => {} };
  rebound.load();
  const distinct = other();
  distinct.load();
}";
    with_indexed_files(&[("hook.ts", hook), ("editor.tsx", editor)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        for (line, name, sites) in [(2, "load", &[8][..]), (3, "reset", &[7, 9, 12][..])] {
            let column = column_of(hook, line, name);
            let calls = runtime
                .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                    path: Some("hook.ts".into()),
                    line: Some(line),
                    column: Some(column),
                    ..Default::default()
                })))
                .expect("arrow callers")
                .0;
            assert_eq!(
                calls
                    .matches
                    .iter()
                    .filter_map(|row| row.call_line)
                    .collect::<Vec<_>>(),
                sites
            );
            assert!(
                calls.matches.iter().all(|row| row.source_symbol == "Editor"
                    && row.enclosing_anonymous_callback.is_some())
            );
            let refs = runtime
                .block_on(server.find_references(Parameters(FindReferencesParams {
                    path: Some("hook.ts".into()),
                    line: Some(line),
                    column: Some(column),
                    include_definition: Some(false),
                    ..Default::default()
                })))
                .expect("arrow references")
                .0;
            assert_eq!(refs.matches.len(), sites.len() + 1);
            assert!(
                refs.matches
                    .iter()
                    .any(|row| row.path == "hook.ts" && row.line == 4)
            );
        }
        let definition = runtime
            .block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                path: Some("editor.tsx".into()),
                line: Some(8),
                column: Some(column_of(editor, 8, "load")),
                ..Default::default()
            })))
            .expect("written property")
            .0;
        assert_eq!(definition.matches.len(), 1);
        assert_eq!(definition.matches[0].line, 4);
        let local = runtime
            .block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                path: Some("editor.tsx".into()),
                line: Some(12),
                column: Some(column_of(editor, 12, "clear")),
                ..Default::default()
            })))
            .expect("follow destructured binding")
            .0;
        assert_eq!(local.matches.len(), 1);
        assert_eq!(local.matches[0].line, 11);
        let outgoing = runtime
            .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                symbol: Some("Editor".into()),
                ..Default::default()
            })))
            .expect("editor calls")
            .0;
        let cleared: Vec<_> = outgoing
            .matches
            .iter()
            .filter(|row| row.call_line == Some(12))
            .map(|row| (row.path.as_str(), row.line))
            .collect();
        assert_eq!(cleared, [("hook.ts", 3)]);
        let load = outgoing
            .matches
            .iter()
            .filter(|row| row.call_line == Some(8))
            .collect::<Vec<_>>();
        assert_eq!(load.len(), 1);
        assert_eq!(load[0].line, 2);
        let followed = runtime
            .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                target: load[0].target_ref.clone(),
                ..Default::default()
            })))
            .expect("follow the arrow rather than the property")
            .0;
        assert_eq!(followed.matches.len(), 1);
        assert_eq!(followed.matches[0].call_line, Some(8));
    });
}

#[test]
fn typescript_unused_function_outline_does_not_borrow_namesake_references() {
    let source = "function make() {
  function build() {}
}
function build() {}
build();";
    with_indexed_files(&[("main.ts", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let symbols = runtime
            .block_on(server.search_symbol(Parameters(SearchSymbolParams {
                query: "build".into(),
                ..Default::default()
            })))
            .expect("both functions")
            .0;
        for (line, expected) in [(2, &[][..]), (4, &[5])] {
            let target = symbols
                .matches
                .iter()
                .find(|row| row.line == line)
                .expect("function outline");
            let refs = runtime
                .block_on(server.find_references(Parameters(FindReferencesParams {
                    target: target.target_ref.clone(),
                    include_definition: Some(false),
                    ..Default::default()
                })))
                .expect("references to this outline only")
                .0;
            assert_eq!(refs.mode, NavigationMode::Precise);
            assert_eq!(
                refs.matches.iter().map(|row| row.line).collect::<Vec<_>>(),
                expected
            );
        }
    });
}

#[test]
fn typescript_factory_callers_separate_known_and_escaped_receivers() {
    let factory = "export function make() {
  function save() {}
  return { save };
}";
    let calls = "import { make } from './factory';
declare function share(o: unknown): void;
export function run(other: any) {
  const own = make();
  own.save();
  const shared = make();
  share(shared);
  shared.save();
  other.save();
}";
    with_indexed_files(&[("factory.ts", factory), ("main.ts", calls)], |server| {
        let answer = tokio::runtime::Runtime::new()
            .expect("runtime")
            .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                path: Some("factory.ts".into()),
                line: Some(2),
                column: Some(column_of(factory, 2, "save")),
                ..Default::default()
            })))
            .expect("named callback callers")
            .0;
        assert!(!answer.completeness.complete);
        let sites = answer
            .matches
            .iter()
            .map(|row| (row.call_line, row.precision.as_deref()))
            .collect::<Vec<_>>();
        assert_eq!(
            sites,
            [(Some(5), Some("precise")), (Some(8), Some("heuristic"))]
        );
    });
}

#[test]
fn typescript_callback_property_calls_belong_only_to_the_selected_body() {
    let contract = "export function run(opts: { finish: () => void }) { opts.finish() }";
    let client = "import { run } from './api'\nfunction flush() {}\nrun({ finish() { flush() } })\nrun({ async finish() { flush() } })\nrun({ finish: () => flush() })\nrun({ finish: function () { flush() } })";
    with_indexed_files(&[("api.ts", contract), ("use.ts", client)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let hits = runtime
            .block_on(
                server.search_text(Parameters(crate::mcp::types::SearchTextParams {
                    query: "finish".into(),
                    ..Default::default()
                })),
            )
            .expect("callback occurrences")
            .0;
        assert_eq!(hits.matches.len(), 6);
        for hit in hits.matches {
            for target in [None, hit.target_ref] {
                let calls = runtime
                    .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                        path: target.is_none().then(|| hit.path.clone()),
                        line: target.is_none().then_some(hit.line),
                        column: target.is_none().then_some(hit.column),
                        target,
                        ..Default::default()
                    })))
                    .expect("outgoing calls")
                    .0;
                let names: Vec<_> = calls
                    .matches
                    .iter()
                    .map(|m| m.target_symbol.as_str())
                    .collect();
                let expected = (hit.path == "use.ts").then_some("flush");
                assert_eq!(names, expected.as_slice(), "{}:{}", hit.path, hit.line);
                if let Some(call) = calls.matches.first() {
                    assert_eq!(call.call_line, Some(hit.line));
                }
            }
        }
        let outline = runtime
            .block_on(server.search_symbol(Parameters(SearchSymbolParams {
                query: "finish".into(),
                ..Default::default()
            })))
            .expect("callback outlines")
            .0
            .matches
            .into_iter()
            .find(|hit| hit.path == "use.ts" && hit.line == 4)
            .expect("async method");
        let calls = runtime
            .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                path: Some(outline.path),
                line: Some(outline.line),
                column: outline.column,
                ..Default::default()
            })))
            .expect("calls from the outline start")
            .0;
        assert_eq!(calls.mode, NavigationMode::Precise);
        assert_eq!(calls.matches.len(), 1);
        assert_eq!(calls.matches[0].call_line, Some(4));
        assert_eq!(calls.matches[0].target_symbol, "flush");
    });
}

#[test]
fn typescript_contextual_accessor_calls_belong_to_the_selected_body() {
    use crate::mcp::types::SearchTextParams;

    let source = "interface Box { value: number }
function read() { return 1 }
function write(n: number) {}
export function make(): Box {
  return { get value() { return read() }, set value(n: number) { write(n) } }
}";
    let usage = "import { make } from './box'\nmake().value;";
    with_indexed_files(&[("box.ts", source), ("use.ts", usage)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let symbols = runtime
            .block_on(server.search_symbol(Parameters(SearchSymbolParams {
                query: "value".into(),
                ..Default::default()
            })))
            .expect("property and accessor outlines")
            .0;
        for (query, outline, expected) in [
            ("value:", Some("value:"), None),
            ("value()", Some("get value"), Some("read")),
            ("value(n", Some("set value"), Some("write")),
            ("value;", None, None),
        ] {
            let hits = runtime
                .block_on(server.search_text(Parameters(SearchTextParams {
                    query: query.into(),
                    ..Default::default()
                })))
                .expect("search for the property")
                .0;
            let hit = &hits.matches[0];
            let text = hit.target_ref.clone().expect("coordinate target");
            let mut targets = vec![None, Some(text)];
            if let Some(start) = outline {
                let column = column_of(source, hit.line, start);
                let symbol = symbols
                    .matches
                    .iter()
                    .find(|row| row.line == hit.line && row.column == Some(column))
                    .expect("selected outline");
                targets.push(Some(symbol.target_ref.clone().expect("outline target")));
                if let Some(callee) = expected {
                    let incoming = runtime
                        .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                            symbol: Some(callee.into()),
                            ..Default::default()
                        })))
                        .expect("accessor caller")
                        .0;
                    assert_eq!(incoming.matches.len(), 1);
                    assert_eq!(
                        incoming.matches[0].source_stable_symbol_id,
                        symbol.stable_symbol_id
                    );
                }
            }
            for target in targets {
                let path = target.is_none().then(|| hit.path.clone());
                let line = target.is_none().then_some(hit.line);
                let column = target.is_none().then_some(hit.column);
                let references = runtime
                    .block_on(server.find_references(Parameters(FindReferencesParams {
                        path: path.clone(),
                        line,
                        column,
                        target: target.clone(),
                        include_definition: Some(false),
                        ..Default::default()
                    })))
                    .expect("contract references")
                    .0;
                assert_eq!(references.mode, NavigationMode::Precise);
                assert!(references.completeness.complete);
                let sites = references
                    .matches
                    .iter()
                    .map(|row| (row.path.as_str(), row.line, row.column));
                assert_eq!(
                    sites.collect::<Vec<_>>(),
                    [
                        ("box.ts", 5, column_of(source, 5, "value()")),
                        ("box.ts", 5, column_of(source, 5, "value(n")),
                        ("use.ts", 2, column_of(usage, 2, "value")),
                    ],
                    "{query}: {target:?}"
                );
                let calls = runtime
                    .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                        path,
                        line,
                        column,
                        target,
                        ..Default::default()
                    })))
                    .expect("accessor calls")
                    .0;
                let callees = calls.matches.iter().map(|call| call.target_symbol.as_str());
                assert!(callees.eq(expected), "{query}: {:?}", calls.matches);
            }
        }
    });
}

#[test]
fn typescript_method_and_destructured_binding_keep_distinct_callers() {
    let source = concat!(
        "interface Registry { mount(): void; }\n",
        "function build(): Registry {\n",
        "  return {\n",
        "    mount() {}\n",
        "  };\n",
        "}\n",
        "function run() {\n",
        "  const { mount } = build();\n",
        "  mount();\n",
        "}\n",
        "function direct(reg: Registry) { reg.mount(); }\n",
    );
    with_indexed_files(&[("app.ts", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime should start");
        let binding = runtime
            .block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                path: Some("app.ts".to_owned()),
                line: Some(9),
                column: Some(3),
                ..Default::default()
            })))
            .expect("locate destructured method")
            .0;
        assert_eq!(binding.matches[0].line, 8);
        let methods = runtime
            .block_on(server.search_symbol(Parameters(SearchSymbolParams {
                query: "mount".to_owned(),
                ..Default::default()
            })))
            .expect("search for method")
            .0;
        let implementation = methods
            .matches
            .iter()
            .find(|hit| hit.line == 4)
            .expect("method");
        let at_binding = runtime
            .block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                path: Some("app.ts".to_owned()),
                line: Some(8),
                column: Some(11),
                ..Default::default()
            })))
            .expect("select the local declaration")
            .0;
        assert_eq!(at_binding.matches[0].line, 8);
        for (target, line) in [
            (at_binding.matches[0].target_ref.clone(), 9),
            (binding.matches[0].target_ref.clone(), 9),
            (implementation.target_ref.clone(), 11),
        ] {
            let calls = runtime
                .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                    target,
                    ..Default::default()
                })))
                .expect("follow result target")
                .0;
            assert_eq!(calls.mode, NavigationMode::Precise);
            assert_eq!(calls.matches.len(), 1);
            assert_eq!(calls.matches[0].call_line, Some(line));
        }
    });
}

#[test]
fn overload_signatures_and_body_share_only_their_own_callers() {
    let source = "export class Client {\n  async send(x: string): Promise<void>;\n  async send(x: number): Promise<void>;\n  async send(x: string | number) { write(x); }\n  run() { this.send(3); }\n}\nfunction write(x: string | number) {}\n";
    let unrelated = "class Other { send() {} run() { this.send(); } }\n";
    with_indexed_files(
        &[("client.ts", source), ("other.ts", unrelated)],
        |server| {
            let runtime = tokio::runtime::Runtime::new().expect("runtime should start");
            let search = SearchSymbolParams {
                query: "send".to_owned(),
                path_regex: Some("^client[.]ts$".to_owned()),
                ..Default::default()
            };
            let hits = runtime
                .block_on(server.search_symbol(Parameters(search)))
                .expect("search overloads")
                .0
                .matches;
            assert_eq!(hits.len(), 3);
            let definitions = runtime
                .block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                    target: hits[0].target_ref.clone(),
                    ..Default::default()
                })))
                .expect("follow signature")
                .0;
            assert_eq!(definitions.matches.len(), 3);
            for definition in definitions.matches {
                let hit = hits
                    .iter()
                    .find(|hit| hit.line == definition.line)
                    .expect("declaration");
                assert_eq!(definition.stable_symbol_id, hit.stable_symbol_id);
                let calls = runtime
                    .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                        target: definition.target_ref,
                        ..Default::default()
                    })))
                    .expect("follow method overload")
                    .0;
                assert_eq!(calls.matches.len(), 1);
                assert_eq!(calls.matches[0].target_symbol, "write");
                assert_eq!(calls.matches[0].call_line, Some(4));
            }
            for hit in hits {
                let params = FindReferencesParams {
                    target: hit.target_ref,
                    include_definition: Some(false),
                    ..Default::default()
                };
                let references = runtime
                    .block_on(server.find_references(Parameters(params)))
                    .expect("follow overload")
                    .0
                    .matches;
                assert_eq!(references.len(), 1, "declaration on line {}", hit.line);
                assert_eq!(
                    (references[0].path.as_str(), references[0].line),
                    ("client.ts", 5)
                );
            }
        },
    );
}

#[test]
fn typescript_overload_targets_find_the_calls_in_the_implementation() {
    let source = "function parse(value: string) { return Number(value); }
export function read(value: string): number;
export function read(value: string) { return parse(value); }
read('1');
";
    with_indexed_files(&[("client.ts", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let definitions = runtime
            .block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                path: Some("client.ts".into()),
                line: Some(4),
                column: Some(1),
                ..Default::default()
            })))
            .expect("read definitions")
            .0;
        assert_eq!(definitions.matches.len(), 2);
        for definition in definitions.matches {
            let calls = runtime
                .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                    target: definition.target_ref,
                    ..Default::default()
                })))
                .expect("calls in read")
                .0;
            assert_eq!(calls.matches.len(), 1);
            assert_eq!(calls.matches[0].target_symbol, "parse");
            assert_eq!(calls.matches[0].call_line, Some(3));
        }
    });
}
