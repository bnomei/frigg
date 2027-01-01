//! Java and Kotlin target selection across overloads, implicit receivers, and platform
//! source sets. Search targets and source positions must agree on the selected declaration.

use super::*;

mod generated;

#[test]
fn kotlin_binding_prefixes_select_the_local_instead_of_the_enclosing_function() {
    let source = "fun page(): Int {\n    val items = 1\n    var selected = items\n    // val decoy\n    return selected\n}\nfun caller() = page()\n";
    with_indexed_files(&[("Page.kt", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        for (query, line, usage) in [
            ("val items", 2, 3),
            ("var selected", 3, 5),
            ("val decoy", 4, 0),
        ] {
            let hit = runtime
                .block_on(
                    server.search_text(Parameters(crate::mcp::types::SearchTextParams {
                        query: query.into(),
                        context_lines: Some(1),
                        ..Default::default()
                    })),
                )
                .expect("search declaration")
                .0
                .matches
                .remove(0);
            let answers = navigation_answers(server, &json!({"target": hit.target_ref}));
            if usage == 0 {
                assert_eq!(answers[0].1["matches"], json!([]));
                continue;
            }
            for (tool, answer) in &answers[..2] {
                let row = &answer["matches"][0];
                assert_eq!(row["line"], line, "{tool} {query}");
                assert_eq!(row["column"], 9);
            }
            let uses = answers[2].1["matches"].as_array().expect("references");
            assert_eq!(uses.len(), 2);
            assert_eq!(uses[1]["line"], usage);
        }
    });
}

#[test]
fn kotlin_labels_and_literals_are_distinct_from_interpolated_names() {
    let source = r#"fun log(value: Int) {
    println("value: $value")
    // value
    /* value */
    listOf(1).forEach value@{ return@value }
}"#;
    with_indexed_files(&[("Log.kt", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let hits = runtime
            .block_on(
                server.search_text(Parameters(crate::mcp::types::SearchTextParams {
                    query: "value".into(),
                    ..Default::default()
                })),
            )
            .expect("text search")
            .0;
        assert_eq!(hits.matches.len(), 7);
        for hit in hits.matches.iter().filter(|hit| hit.line != 1) {
            for question in [
                json!({"target":hit.target_ref}),
                json!({"path":hit.path, "line":hit.line, "column":hit.column}),
            ] {
                let answers = navigation_answers(server, &question);
                if hit.line != 2 || hit.column == 14 {
                    for (tool, answer) in answers {
                        assert_eq!(answer["matches"], json!([]), "{tool}: {question}");
                        assert_eq!(answer["target_selection"]["status"], "unresolved");
                    }
                } else {
                    assert_eq!(answers[0].1["matches"][0]["line"], 1);
                    assert_eq!(answers[0].1["matches"][0]["column"], 9);
                }
            }
        }
    });
}

#[test]
fn java_member_search_targets_do_not_select_the_receiver_or_caller() {
    let java = "class Item {\n    int id;\n    boolean valid() { return true; }\n    boolean check(Item it) { return it.valid() && it.id > 0; }\n}\n";
    let kotlin = "fun pick(x: String) = x\nfun pick(x: Int) = x\nfun takes(f: (Int) -> Any) {}\nfun run(item: Item?) { takes(::pick); item?.valid() }\n";
    with_indexed_files(&[("Item.java", java), ("App.kt", kotlin)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        for (source, query, name, line) in [
            (java, ".id", "id", 2),
            (java, ".valid() &&", "valid", 3),
            (java, "it.valid", "it", 4),
            (kotlin, "::pick", "pick", 2),
            (kotlin, "?.valid()", "valid", 3),
        ] {
            let search = crate::mcp::types::SearchTextParams {
                query: query.to_owned(),
                ..Default::default()
            };
            let hit = runtime
                .block_on(server.search_text(Parameters(search)))
                .expect("member search")
                .0
                .matches
                .remove(0);
            assert_eq!(hit.column, column_of(source, 4, query));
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
                    .expect("follow member")
                    .0;
                assert_eq!(answer.matches.len(), 1, "{query}");
                let found = &answer.matches[0];
                assert_eq!((found.symbol.as_str(), found.line), (name, line), "{query}");
            }
        }
    });
}

#[test]
fn annotated_jvm_declarations_have_one_name_both_in_the_outline_and_in_the_index() {
    let java = "class A {\n@Deprecated\nstatic void send() { flush(); }\nvoid run() { send(); }\n\
                @Deprecated\nvoid save(int n) {} @Deprecated\nvoid save(String s) {}\n\
                void call() { save(1); save(\"s\"); }\nprivate boolean top, bottom;\nstatic void flush() {}\n}\n@interface Marker {}\n";
    let kotlin = "@Deprecated(\"old\")\nprivate fun show() { flush() }\nfun run() = show()\n\
                  @Deprecated(\"old\")\nfun echo(echo: Int) = echo\nfun call() = echo(1)\n\
                  @Deprecated(\"old\")\nfun wrap(): Int {\nfun wrap() = 3\nreturn wrap()\n}\nfun use() = wrap()\n\
                  @Deprecated(\"old\")\nannotation class Dispatcher\nfun flush() {}\n";
    with_indexed_files(&[("A.java", java), ("K.kt", kotlin)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime should start");
        for (name, kind, column) in [
            ("top", "field", 17),
            ("bottom", "field", 22),
            ("Marker", "interface", 12),
            ("Dispatcher", "class", 18),
        ] {
            let search = SearchSymbolParams {
                query: name.to_owned(),
                ..Default::default()
            };
            let found = runtime
                .block_on(server.search_symbol(Parameters(search)))
                .expect("search")
                .0;
            let params = GoToDefinitionParams {
                target: found.matches[0].target_ref.clone(),
                ..Default::default()
            };
            let answer = runtime
                .block_on(server.go_to_definition(Parameters(params)))
                .expect("definition")
                .0;
            let hit = &answer.matches[0];
            assert_eq!(hit.symbol, name);
            assert_eq!(hit.kind.as_deref(), Some(kind));
            assert_eq!(hit.column, column);
        }
        let references = |question: Value| {
            let params = serde_json::from_value(question).expect("a question is valid");
            let answer = runtime.block_on(server.find_references(Parameters(params)));
            serde_json::to_value(answer.expect("there should be an answer").0)
                .expect("an answer is JSON")
        };
        for (path, source, name, line, column, call) in [
            ("A.java", java, "send", 3, 13, 4),
            ("K.kt", kotlin, "show", 2, 13, 3),
        ] {
            let incoming = runtime
                .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                    path: Some(path.into()),
                    line: Some(line),
                    column: Some(column_of(source, line, "flush")),
                    ..Default::default()
                })))
                .expect("caller of flush")
                .0;
            let [caller] = incoming.matches.as_slice() else {
                panic!("expected one caller in {path}");
            };
            assert_eq!((caller.line, caller.column), (line, column), "{path}");
            let place = references(json!({"path": path, "line": line, "column": column}));
            assert_eq!(place["mode"], "precise");
            for question in [
                json!({"symbol": name}),
                json!({"symbol": name, "path": path}),
            ] {
                let answer = references(question.clone());
                assert_eq!(answer["mode"], "precise", "{question}");
                assert_eq!(answer["total_matches"], 2);
                assert_eq!(answer["matches"][0]["line"], line);
                assert_eq!(answer["matches"][0]["column"], column);
                assert_eq!(answer["matches"][1]["line"], call);
                assert_eq!(
                    answer["target_selection"]["selected_stable_symbol_id"],
                    place["target_selection"]["selected_stable_symbol_id"]
                );
            }
        }
        // The second annotation shares the first overload's line. Same-named parameters
        // and local functions must remain independently selectable.
        for (path, name, places) in [
            ("A.java", "save", [(6, 6), (7, 6)]),
            ("K.kt", "echo", [(5, 5), (5, 10)]),
            ("K.kt", "wrap", [(8, 5), (9, 5)]),
        ] {
            let answer = references(json!({"symbol": name, "path": path}));
            let selection = &answer["target_selection"];
            assert_eq!(selection["status"], "disambiguation_required");
            assert_eq!(selection["candidate_count"], 2);
            let mut ids = BTreeSet::new();
            for (index, (line, column)) in places.into_iter().enumerate() {
                let choice = &selection["candidates"][index];
                assert_eq!(choice["line"], line);
                assert_eq!(choice["column"], column);
                let at = references(json!({"path": path, "line": line, "column": column}));
                assert_eq!(at["matches"][0]["column"], column);
                assert_eq!(at["total_matches"], 2);
                let id = &at["target_selection"]["selected_stable_symbol_id"];
                assert!(ids.insert(id.as_str().expect("a selected symbol has an id").to_owned()));
            }
        }
        let outer = references(json!({"symbol": "wrap"}));
        assert_eq!(outer["mode"], "precise");
        assert_eq!(outer["matches"][1]["line"], 12);
        let search = SearchSymbolParams {
            query: "save".to_owned(),
            ..Default::default()
        };
        let found = runtime.block_on(server.search_symbol(Parameters(search)));
        let second = found
            .expect("the overloads should be found")
            .0
            .matches
            .into_iter()
            .find(|row| row.line == 6)
            .expect("the second annotation is on line 6");
        let answer = references(json!({"target": second.target_ref}));
        assert_eq!(answer["mode"], "precise");
        assert_eq!(answer["matches"][0]["line"], 7);
        assert_eq!(
            answer["matches"][1]["column"],
            column_of(java, 8, "save(\"s\"")
        );
    });
}

#[test]
fn java_new_calls_the_selected_constructor_but_still_references_the_class() {
    let files = [
        (
            "Timeout.java",
            concat!(
                "class Timeout {\n",
                "    public Timeout(int seconds) {}\n",
                "    public Timeout(String name) {}\n",
                "}\nclass Ready {}\n",
            ),
        ),
        (
            "Client.java",
            concat!(
                "class Client {\n    void poll() {\n",
                "        new Timeout(1);\n",
                "        new Timeout(\"job\"); new Ready();\n",
                "    }\n}\n",
            ),
        ),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let constructors = runtime
            .block_on(
                server.search_text(Parameters(crate::mcp::types::SearchTextParams {
                    query: "new Timeout(".into(),
                    ..Default::default()
                })),
            )
            .expect("constructor uses")
            .0;
        assert_eq!(constructors.matches.len(), 2);
        for (hit, expected) in constructors.matches.iter().zip([2, 3]) {
            for params in [
                GoToDefinitionParams {
                    target: hit.target_ref.clone(),
                    ..Default::default()
                },
                GoToDefinitionParams {
                    path: Some(hit.path.clone()),
                    line: Some(hit.line),
                    column: Some(hit.column),
                    ..Default::default()
                },
            ] {
                let found = runtime
                    .block_on(server.go_to_definition(Parameters(params)))
                    .expect("follow new")
                    .0;
                assert_eq!(found.matches.len(), 1);
                assert_eq!(
                    (found.matches[0].path.as_str(), found.matches[0].line),
                    ("Timeout.java", expected)
                );
            }
        }
        let incoming = |target| {
            runtime
                .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                    target,
                    ..Default::default()
                })))
                .expect("callers")
                .0
                .matches
                .iter()
                .map(|call| (call.call_line, call.call_column))
                .collect::<Vec<_>>()
        };
        let outgoing = runtime
            .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                path: Some("Client.java".to_owned()),
                line: Some(2),
                column: Some(10),
                ..Default::default()
            })))
            .expect("calls in poll")
            .0;
        let expected = [
            (3, 13, 2, 12, "constructor"),
            (4, 13, 3, 12, "constructor"),
            (4, 33, 5, 7, "class"),
        ];
        assert_eq!(outgoing.matches.len(), expected.len());
        for (call, (row, column, line, col, kind)) in outgoing.matches.iter().zip(expected) {
            let site = (Some(row), Some(column));
            assert_eq!((call.call_line, call.call_column), site);
            assert_eq!(call.line, line);
            assert_eq!(incoming(call.target_ref.clone()), [site]);
            let definition = runtime
                .block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                    target: call.target_ref.clone(),
                    ..Default::default()
                })))
                .expect("follow the outgoing target")
                .0;
            assert_eq!(definition.matches.len(), 1);
            let hit = &definition.matches[0];
            assert_eq!(hit.path, "Timeout.java");
            assert_eq!((hit.line, hit.kind.as_deref()), (line, Some(kind)));
            let from_cursor = runtime
                .block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                    path: Some("Client.java".to_owned()),
                    line: Some(row),
                    column: Some(column),
                    ..Default::default()
                })))
                .expect("constructor invocation")
                .0;
            assert_eq!(from_cursor.matches.len(), 1);
            let direct = &from_cursor.matches[0];
            assert_eq!(direct.path, "Timeout.java");
            assert_eq!((direct.line, direct.column), (line, col));
            assert_eq!(direct.kind.as_deref(), Some(kind));
            assert_eq!(incoming(direct.target_ref.clone()), [site]);
        }
        let uses = runtime
            .block_on(server.find_references(Parameters(FindReferencesParams {
                path: Some("Timeout.java".to_owned()),
                line: Some(1),
                column: Some(7),
                include_definition: Some(false),
                ..Default::default()
            })))
            .expect("class references")
            .0;
        let sites = uses.matches.iter().map(|hit| (hit.line, hit.column));
        assert_eq!(sites.collect::<Vec<_>>(), [(3, 13), (4, 13)]);
        assert!(incoming(uses.matches[0].target_ref.clone()).is_empty());
    });
}

#[test]
fn kotlin_equality_without_a_link_selects_neither_operand_nor_caller() {
    use crate::mcp::types::{
        ImpactSectionExecution, NavigationTargetSelectionStatus, SearchTextParams,
    };

    let path = "src/main/kotlin/Entry.kt";
    let source = "val current = Any()
val subscription = Any()
fun same() = current == subscription
fun changed() = current!=subscription
class Entry {
    override fun equals(other: Any?) = other === this
    fun distinct(other: Any?) = other!==this
}
fun caller() = same()
";
    with_indexed_files(&[(path, source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        for (line, op) in [(3, "=="), (4, "!="), (6, "==="), (7, "!==")] {
            let hit = runtime
                .block_on(server.search_text(Parameters(SearchTextParams {
                    query: op.into(),
                    glob: Some("Entry.kt".into()),
                    ..Default::default()
                })))
                .expect("operator search")
                .0
                .matches
                .into_iter()
                .find(|hit| hit.line == line)
                .expect("comparison");
            let target = json!({"target":hit.target_ref});
            let cursors = (hit.column..hit.column + op.len())
                .map(|column| json!({"path":path, "line":line, "column":column}));
            for question in std::iter::once(target).chain(cursors) {
                for (tool, answer) in navigation_answers(server, &question) {
                    let selection = &answer["target_selection"];
                    assert_eq!(selection["status"], "unresolved", "{tool} {question}");
                    assert_eq!(selection["symbol_query"], op, "{tool} {question}");
                    assert_eq!(answer["matches"], json!([]), "{tool} {question}");
                }
            }
            let impact = runtime
                .block_on(server.impact_bundle(Parameters(ImpactBundleParams {
                    target: hit.target_ref,
                    ..Default::default()
                })))
                .expect("operator impact")
                .0;
            assert_eq!(impact.symbol, op);
            assert_eq!(
                impact.target_selection.expect("selection").status,
                NavigationTargetSelectionStatus::Unresolved
            );
            assert!(!impact.completeness.complete);
            assert!(impact.incoming_calls.is_empty());
            assert!(impact.sections.iter().all(|section| {
                section.execution == ImpactSectionExecution::NotRunTargetUnresolved
            }));
        }
        let column = column_of(source, 4, "!=");
        for (column, line) in [(column - 1, 1), (column + 2, 2)] {
            let answer = runtime
                .block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                    path: Some(path.into()),
                    line: Some(4),
                    column: Some(column),
                    ..Default::default()
                })))
                .expect("adjacent operand")
                .0;
            assert_eq!(answer.matches[0].line, line);
        }
    });
}

#[test]
fn implicit_kotlin_receivers_do_not_navigate_to_the_enclosing_method() {
    let path = "src/main/kotlin/Part.kt";
    let source = r#"class Part(val id: Int)
fun label(part: Part?) = part?.let { ":${it.id}" }
fun explicit(part: Part) = part.let { it -> it.id }
"#;
    with_indexed_files(&[(path, source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let hits = runtime
            .block_on(
                server.search_text(Parameters(crate::mcp::types::SearchTextParams {
                    query: "it.id".into(),
                    ..Default::default()
                })),
            )
            .expect("implicit and explicit uses")
            .0
            .matches;
        assert_eq!(hits.len(), 2);
        for hit in hits {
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
                    .expect("lambda parameter")
                    .0;
                if hit.line == 2 {
                    assert!(answer.matches.is_empty());
                    assert!(!answer.completeness.complete);
                } else {
                    assert_eq!(answer.matches[0].column, column_of(source, 3, "it ->"));
                }
            }
        }
    });
}

#[test]
fn kotlin_package_extensions_in_unknown_lambdas_are_only_guesses() {
    let actions = "package feed
import lib.Scope
fun Scope.loadFeed(flag: Boolean = false) {}
private fun Scope.onlyMine() {}
fun Scope.repeatIt() {}
fun String.repeatIt() {}
fun Scope.otherFeed() {}
";
    let run = "package feed
import lib.Rule
fun run(rule: Rule) = rule.measure {
    loadFeed()
    onlyMine()
    repeatIt()
    otherFeed()
    rule.loadFeed()
    loadFeed(1, 2)
}
fun noScope() = loadFeed()
";
    let files = [
        ("src/main/kotlin/Actions.kt", actions),
        ("src/main/kotlin/Run.kt", run),
        (
            "src/main/kotlin/Use.kt",
            "package app\nimport feed.loadFeed\nimport lib.Rule\nfun use(rule: Rule) = rule.measure { loadFeed() }\n",
        ),
        (
            "src/main/kotlin/Other.kt",
            "package different\nimport lib.Rule\nfun Rule.otherFeed() {}\nfun other(rule: Rule) = rule.measure { loadFeed() }\n",
        ),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let references = |line, name| {
            let answer = runtime
                .block_on(server.find_references(Parameters(FindReferencesParams {
                    path: Some(files[0].0.into()),
                    line: Some(line),
                    column: Some(column_of(actions, line, name)),
                    include_definition: Some(false),
                    ..Default::default()
                })))
                .expect("extension references")
                .0;
            assert_eq!(answer.mode, NavigationMode::PrecisePartial);
            assert!(!answer.completeness.complete);
            answer
                .matches
                .into_iter()
                .map(|row| (row.path, row.line, row.precision.unwrap_or_default()))
                .collect::<BTreeSet<_>>()
        };
        let local = |line| (files[1].0.to_owned(), line, "heuristic".to_owned());
        assert_eq!(
            references(3, "loadFeed"),
            BTreeSet::from([
                local(4),
                (files[2].0.to_owned(), 2, "precise".to_owned()),
                (files[2].0.to_owned(), 4, "heuristic".to_owned()),
            ])
        );
        assert!(references(4, "onlyMine").is_empty());
        assert!(references(5, "repeatIt").is_empty());
        // A namesake in another package doesn't compete in `feed`.
        assert_eq!(references(7, "otherFeed"), BTreeSet::from([local(7)]));
    });
}

#[test]
fn kotlin_imported_extension_is_only_a_hint_for_an_unknown_receiver() {
    let extension = "package data
import lib.Cursor
fun <T> Cursor.map(block: (Cursor) -> T): List<T> = TODO()
";
    let usage = "package app
import data.map
import lib.Database
interface Mapper { fun map(value: Int): String }
fun read(db: Database, mapper: Mapper) = db.query().use { cursor ->
    cursor.map {
        mapper.map(1)
    }
    cursor.map(1, 2)
}
";
    with_indexed_files(&[("Data.kt", extension), ("Use.kt", usage)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let definition = runtime
            .block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                path: Some("Use.kt".into()),
                line: Some(6),
                column: Some(column_of(usage, 6, ".map") + 1),
                ..Default::default()
            })))
            .expect("unknown cursor type")
            .0;
        assert!(definition.matches.is_empty());
        assert!(!definition.completeness.complete);
        let actions = json!(definition.recovery.next_actions);
        assert_eq!(actions[0]["tool"], "go_to_definition", "{actions}");
        assert_eq!(actions[0]["arguments"]["path"], "Data.kt");
        assert_eq!(actions[0]["arguments"]["line"], 3);
        let callers = runtime
            .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                path: Some("Data.kt".into()),
                line: Some(3),
                column: Some(column_of(extension, 3, "map")),
                ..Default::default()
            })))
            .expect("possible callers")
            .0;
        assert!(!callers.completeness.complete);
        assert_eq!(callers.matches.len(), 1);
        assert_eq!(callers.matches[0].call_line, Some(6));
        assert_eq!(callers.matches[0].precision.as_deref(), Some("heuristic"));
    });
}

#[test]
fn kotlin_member_extension_hint_stays_with_its_owner() {
    let files = [
        (
            "Presenter.kt",
            "package app
import android.content.Intent
class Presenter {
    private fun Array<String>.addresses() {}
    fun read(intent: Intent) = intent.getStringArrayExtra(Intent.EXTRA_EMAIL)?.addresses()
}",
        ),
        (
            "Mail.java",
            "package app; class Mail { void addresses() {} }",
        ),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let answer = runtime
            .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                path: Some(files[0].0.into()),
                line: Some(4),
                column: Some(column_of(files[0].1, 4, "addresses")),
                ..Default::default()
            })))
            .expect("member callers")
            .0;
        assert_eq!(answer.mode, NavigationMode::PrecisePartial);
        assert!(!answer.completeness.complete);
        assert_eq!(answer.matches.len(), 1);
        assert_eq!(answer.matches[0].call_line, Some(5));
        assert_eq!(answer.matches[0].precision.as_deref(), Some("heuristic"));
        let call = runtime
            .block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                path: Some(files[0].0.into()),
                line: Some(5),
                column: Some(column_of(files[0].1, 5, "addresses") + 2),
                ..Default::default()
            })))
            .expect("inspect the unresolved call")
            .0;
        assert!(call.matches.is_empty());
        let actions = json!(call.recovery.next_actions);
        assert_eq!(actions[0]["tool"], "go_to_definition", "{actions}");
        let target = &actions[0]["arguments"];
        assert_eq!(target["path"], files[0].0);
        assert_eq!(target["line"], 4);
        assert_eq!(target["column"], column_of(files[0].1, 4, "addresses"));
    });
}

#[test]
fn kotlin_package_constant_is_a_hint_when_a_base_class_is_missing() {
    let constants = "package app\ninternal const val MARK_READ = \"MARK_READ\"\n";
    let service = "package app
import android.app.Service
class Mail : Service() {
    fun act(action: String) = when (action) {
        MARK_READ -> true
        else -> false
    }
}";
    let files = [
        ("Actions.kt", constants),
        ("Mail.kt", service),
        ("Other.kt", "package other\nconst val MARK_READ = 1\n"),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let usage = column_of(service, 5, "MARK_READ");
        let definition = column_of(constants, 2, "MARK_READ");
        let answer = runtime
            .block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                path: Some("Mail.kt".into()),
                line: Some(5),
                column: Some(usage),
                ..Default::default()
            })))
            .expect("inspect the possible package constant")
            .0;
        assert!(answer.matches.is_empty());
        let actions = json!(answer.recovery.next_actions);
        assert_eq!(actions[0]["tool"], "go_to_definition", "{actions}");
        let target = &actions[0]["arguments"];
        assert_eq!(target["path"], "Actions.kt");
        assert_eq!(target["line"], 2);
        assert_eq!(target["column"], definition);
        let references = runtime
            .block_on(server.find_references(Parameters(FindReferencesParams {
                path: Some("Actions.kt".into()),
                line: Some(2),
                column: Some(definition),
                include_definition: Some(false),
                ..Default::default()
            })))
            .expect("possible constant uses")
            .0;
        assert!(!references.completeness.complete);
        assert_eq!(references.matches.len(), 1);
        let row = &references.matches[0];
        assert_eq!(row.path, "Mail.kt");
        assert_eq!(row.line, 5);
        assert_eq!(row.precision.as_deref(), Some("heuristic"));
    });
}

#[test]
fn kotlin_platform_calls_select_the_actual_without_losing_common_references() {
    let common = "src/commonMain/kotlin/ui/Language.kt";
    let jvm = "src/jvmMain/kotlin/ui/Language.jvm.kt";
    let android = "src/androidMain/kotlin/ui/Language.android.kt";
    let files = [
        (
            common,
            "package ui\nexpect fun applyLanguage()\nfun reset() = applyLanguage()\nfun choose() = applyLanguage()\n",
        ),
        (
            jvm,
            "package ui\nfun update() {\n    applyLanguage()\n}\nactual fun applyLanguage() {}\n",
        ),
        (
            android,
            "package ui\nfun sync() {\n    applyLanguage()\n    applyLanguage()\n}\nactual fun applyLanguage() {}\n",
        ),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let hits = runtime
            .block_on(
                server.search_text(Parameters(crate::mcp::types::SearchTextParams {
                    query: "applyLanguage".into(),
                    ..Default::default()
                })),
            )
            .expect("search calls")
            .0;
        // These two source sets sort on opposite sides of commonMain in the SCIP ids.
        for (path, definition, calls) in [(jvm, 5, 1), (android, 6, 2), (common, 2, 5)] {
            let hit = hits
                .matches
                .iter()
                .find(|m| m.path == path && m.line == 3)
                .expect("call");
            for question in [
                json!({"path": path, "line": hit.line, "column": hit.column}),
                json!({"target": hit.target_ref}),
            ] {
                for (tool, answer) in navigation_answers(server, &question) {
                    let rows = answer["matches"].as_array().expect("matches");
                    match tool {
                        "go_to_definition" | "find_declarations" => {
                            assert_eq!(rows.len(), 1, "{tool} {path}");
                            assert_eq!(rows[0]["path"], path, "{tool} {path}");
                            assert_eq!(rows[0]["line"], definition);
                            assert_eq!(rows[0]["column"], 12);
                        }
                        "find_references" => {
                            let refs = rows.iter().filter(|row| row["match_kind"] == "reference");
                            assert_eq!(refs.count(), calls, "{path}");
                        }
                        "incoming_calls" => assert_eq!(rows.len(), calls, "{path}"),
                        "find_implementations" if path == common => {
                            let paths = rows.iter().map(|row| row["path"].as_str());
                            assert_eq!(paths.collect::<Vec<_>>(), [Some(android), Some(jvm)]);
                        }
                        _ => {}
                    }
                }
            }
        }
    });
}

#[test]
fn kotlin_package_segments_do_not_select_a_same_named_import() {
    let path = "src/main/kotlin/Use.kt";
    let files = [
        ("src/main/kotlin/App.kt", "package lib.app\nval app = 1\n"),
        (path, "import lib.app.app as value\nval result = value\n"),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let hits = runtime
            .block_on(
                server.search_text(Parameters(crate::mcp::types::SearchTextParams {
                    query: "app".into(),
                    glob: Some("Use.kt".into()),
                    ..Default::default()
                })),
            )
            .expect("import")
            .0;
        assert_eq!(hits.matches.len(), 2);
        for hit in hits.matches {
            for question in [
                json!({"target":hit.target_ref}),
                json!({"path":path, "line":1, "column":hit.column}),
            ] {
                let answers = navigation_answers(server, &question);
                if hit.column == 16 {
                    assert_eq!(answers[0].1["matches"][0]["line"], 2);
                } else {
                    for (tool, answer) in answers {
                        assert_eq!(answer["target_selection"]["status"], "unresolved", "{tool}");
                        assert_eq!(answer["matches"], json!([]), "{tool}");
                    }
                }
            }
        }
    });
}

#[test]
fn kotlin_trailing_lambda_calls_exclude_imports_and_function_values() {
    let files = [
        (
            "src/main/kotlin/Theme.kt",
            "package ui\nfun theme(content: () -> Unit) { content() }\n",
        ),
        (
            "src/main/kotlin/App.kt",
            "package app\nimport ui.theme\nfun main() {\n    theme { }\n    val builder = ::theme\n}\n",
        ),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let calls = runtime
            .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                path: Some(files[0].0.to_owned()),
                line: Some(2),
                column: Some(5),
                ..Default::default()
            })))
            .expect("theme callers")
            .0;
        assert_eq!(calls.matches.len(), 1);
        assert_eq!(calls.matches[0].call_line, Some(4));
    });
}

#[test]
fn kotlin_unresolved_calls_do_not_turn_boolean_properties_into_functions() {
    let path = "src/main/kotlin/App.kt";
    let source = "package demo
import vendor.Foreign
class Application : Foreign() {
    companion object {
        var debugFlag: Boolean = false
        val onReady: (Boolean) -> Unit = {}
    }
    override fun setup() {
        getScope().configure {
            debugFlag(true)
            onReady(true)
        }
        debugFlag = false
    }
}
fun read() = Application.debugFlag
";
    with_indexed_files(&[(path, source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        for (line, expected) in [(5, vec![13, 16]), (6, vec![11])] {
            let references = runtime
                .block_on(server.find_references(Parameters(FindReferencesParams {
                    path: Some(path.into()),
                    line: Some(line),
                    column: Some(13),
                    include_definition: Some(false),
                    ..Default::default()
                })))
                .expect("property references")
                .0;
            let mut lines: Vec<_> = references.matches.iter().map(|row| row.line).collect();
            lines.sort_unstable();
            assert_eq!(lines, expected);
        }
    });
}

#[test]
fn kotlin_invoke_callers_exclude_named_arguments_and_value_reads() {
    let path = "src/main/kotlin/Search.kt";
    let source = "class Search { operator fun invoke(query: String) = query }
class Screen(val search: Search) {
    fun run() = search(\"query\")
}
fun create(search: Search) = Screen(search = search)
";
    with_indexed_files(&[(path, source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let calls = runtime
            .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                path: Some(path.into()),
                line: Some(1),
                column: Some(column_of(source, 1, "invoke")),
                ..Default::default()
            })))
            .expect("operator callers")
            .0;
        assert_eq!(calls.matches.len(), 1);
        assert_eq!(calls.matches[0].call_line, Some(3));
        assert_eq!(
            calls.matches[0].call_column,
            Some(column_of(source, 3, "(\""))
        );
    });
}

#[test]
fn kotlin_resolved_operators_are_calls_in_both_directions() {
    let path = "src/main/kotlin/Store.kt";
    let source = "class Store {
    operator fun get(index: Int): Int = 1
    operator fun set(index: Int, value: Int) {}
    operator fun contains(item: Int) = false
}
fun copy(store: Store, array: IntArray) {
    store[1] = store[2]
    array[0] = array[1]
    if (1 in store) return
    val reader = store::get
}
";
    with_indexed_files(&[(path, source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let outgoing = runtime
            .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                path: Some(path.into()),
                line: Some(6),
                column: Some(5),
                ..Default::default()
            })))
            .expect("calls in copy")
            .0;
        assert_eq!(outgoing.matches.len(), 3);
        for (name, declaration, line, token) in [
            ("get", 2, 7, "[2]"),
            ("set", 3, 7, "[1]"),
            ("contains", 4, 9, "in "),
        ] {
            let column = column_of(source, line, token);
            assert!(outgoing.matches.iter().any(|call| {
                call.target_symbol == name
                    && call.call_line == Some(line)
                    && call.call_column == Some(column)
            }));
            let incoming = runtime
                .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                    path: Some(path.into()),
                    line: Some(declaration),
                    column: Some(column_of(source, declaration, name)),
                    ..Default::default()
                })))
                .expect("operator callers")
                .0;
            assert_eq!(incoming.matches.len(), 1);
            assert_eq!(incoming.matches[0].call_line, Some(line));
            assert_eq!(incoming.matches[0].call_column, Some(column));
        }
    });
}

#[test]
fn kotlin_delegate_operators_offer_property_search_without_inventing_calls() {
    let path = "src/main/kotlin/Preferences.kt";
    let source = "import kotlin.properties.ReadWriteProperty
import kotlin.reflect.KProperty
class Preference<T>(val value: T) : ReadWriteProperty<Any?, T> {
    override fun getValue(ref: Any?, property: KProperty<*>): T = value
    override fun setValue(ref: Any?, property: KProperty<*>, value: T) {}
    fun getValue(key: String) = value
}
class Plain {
    fun setValue(ref: Any?, property: KProperty<*>, value: Int) {}
}
fun explicit(pref: Preference<Int>) = pref.getValue(\"key\")
fun local() {
    fun getValue() = 1
    getValue()
}
class Other { operator fun getValue(ref: Any?, property: KProperty<*>) = 1 }
fun direct(other: Other, prop: KProperty<*>) = other.getValue(null, prop)
val count by Other()
";
    let settings = "var enabled: Boolean by Preference(true)\nfun read() = enabled\n";
    let files = [(path, source), ("src/main/kotlin/Settings.kt", settings)];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        for (line, name, pivot, sites) in [
            (4, "getValue", Some("by Preference"), &[][..]),
            (5, "setValue", Some("by Preference"), &[]),
            (6, "getValue", None, &[11]),
            (9, "setValue", None, &[]),
            (13, "getValue", None, &[14]),
            (16, "getValue", Some("by Other"), &[17]),
        ] {
            let question = json!({
                "path": path, "line": line, "column": column_of(source, line, name),
                "include_definition": false,
            });
            let answers = navigation_answers(server, &question);
            let definition = &answers[0].1;
            assert_eq!(definition["mode"], "precise");
            assert_eq!(definition["matches"][0]["line"], line);
            for (tool, answer) in &answers {
                let field = match *tool {
                    "find_references" => "line",
                    "incoming_calls" => "call_line",
                    _ => continue,
                };
                let rows = answer["matches"].as_array().expect("matches");
                let lines = rows.iter().map(|row| row[field].as_u64().expect("site"));
                assert_eq!(lines.collect::<Vec<_>>(), sites, "{tool} {line}");
                assert_eq!(
                    answer["completeness"]["complete"],
                    pivot.is_none(),
                    "{tool} {line}"
                );
                if let Some(query) = pivot {
                    assert_eq!(answer["mode"], "precise_partial");
                    assert_eq!(answer["next_actions"][0]["arguments"]["query"], query);
                    if sites.is_empty() {
                        assert_eq!(answer["zero_hit_reason"], "query_miss");
                    } else {
                        assert_eq!(rows[0]["precision"], "precise");
                    }
                }
            }
            if pivot.is_none() || !sites.is_empty() {
                continue;
            }
            let params = ImpactBundleParams {
                target: serde_json::from_value(definition["matches"][0]["target_ref"].clone())
                    .expect("definition target"),
                ..Default::default()
            };
            let impact = runtime
                .block_on(server.impact_bundle(Parameters(params)))
                .expect("impact")
                .0;
            assert!(!impact.completeness.complete);
            assert_eq!(impact.references_mode, NavigationMode::PrecisePartial);
            assert_eq!(impact.incoming_calls_mode, NavigationMode::PrecisePartial);
            assert!(impact.references.is_empty() && impact.incoming_calls.is_empty());
            let actions = json!(impact.recovery.next_actions);
            assert_eq!(actions[0]["tool"], "search_text");
            let search = serde_json::from_value(actions[0]["arguments"].clone()).expect("search");
            let found = runtime
                .block_on(server.search_text(Parameters(search)))
                .expect("pivot")
                .0;
            assert_eq!(found.matches.len(), 1);
            assert_eq!(found.matches[0].path, files[1].0);
        }
        let property = runtime
            .block_on(server.find_references(Parameters(FindReferencesParams {
                path: Some(files[1].0.into()),
                line: Some(1),
                column: Some(5),
                include_definition: Some(false),
                ..Default::default()
            })))
            .expect("delegated property")
            .0;
        assert!(property.completeness.complete);
        assert_eq!(property.matches.len(), 1);
        assert_eq!(property.matches[0].line, 2);
    });
}

#[test]
fn kotlin_local_functions_own_calls_inside_lambdas_and_replay_as_callers() {
    let path = "Rules.kt";
    let source = "fun check(x: Int) = x > 0
fun decide(x: Int): Boolean {
    fun test(n: Int) = check(n)
    fun parse(n: Int): Boolean {
        return listOf(n).any { test(it) }
    }
    return parse(x) || test(x)
}
";
    with_indexed_files(&[(path, source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let callers = runtime
            .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                path: Some(path.into()),
                line: Some(3),
                column: Some(9),
                ..Default::default()
            })))
            .expect("test callers")
            .0;
        assert_eq!(callers.matches.len(), 2);
        for (site, name, owner, calls) in [(5, "parse", 4, &[5][..]), (7, "decide", 2, &[7, 7][..])]
        {
            let caller = callers
                .matches
                .iter()
                .find(|m| m.call_line == Some(site))
                .expect("caller of local test function");
            assert_eq!((caller.source_symbol.as_str(), caller.line), (name, owner));
            let outgoing = runtime
                .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                    target: caller.target_ref.clone(),
                    ..Default::default()
                })))
                .expect("calls from copied caller")
                .0;
            assert_eq!(
                outgoing
                    .matches
                    .iter()
                    .filter_map(|m| m.call_line)
                    .collect::<Vec<_>>(),
                calls
            );
        }
        let test = runtime
            .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                path: Some(path.into()),
                line: Some(3),
                column: Some(9),
                ..Default::default()
            })))
            .expect("local expression body")
            .0;
        assert_eq!(test.matches.len(), 1);
        assert_eq!(test.matches[0].target_symbol, "check");
    });
}

#[test]
fn kotlin_object_methods_own_their_calls_instead_of_the_factory() {
    let path = "src/main/kotlin/Catalog.kt";
    let source = "interface Query { fun users(): Int }
fun count() = 1
fun open(): Query {
    return object : Query {
        override fun users() = count()
    }
}
";
    with_indexed_files(&[(path, source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let callers = runtime
            .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                path: Some(path.into()),
                line: Some(2),
                column: Some(5),
                ..Default::default()
            })))
            .expect("count callers")
            .0;
        assert_eq!(callers.matches.len(), 1);
        assert_eq!(callers.matches[0].source_symbol, "users");
        assert_eq!(callers.matches[0].line, 5);
        let factory = runtime
            .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                path: Some(path.into()),
                line: Some(3),
                column: Some(5),
                ..Default::default()
            })))
            .expect("factory calls")
            .0;
        assert!(factory.matches.is_empty());
    });
}

#[test]
fn kotlin_class_name_shares_primary_constructor_calls_but_not_type_uses() {
    let path = "src/main/kotlin/Editor.kt";
    let source = concat!(
        "class Session<T>(val accepts: (T) -> Boolean = { true })\n",
        "class Editor {\n",
        "    private var session = Session<Boolean>()\n",
        "    fun startEditing(previous: Session<Boolean>) {\n",
        "        session = Session()\n",
        "        session = Session<Boolean> { it }\n",
        "    }\n",
        "}\n",
    );
    with_indexed_files(&[(path, source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let column = |line| Some(column_of(source, line, "Session"));
        // The type annotation on line 4 selects the class but isn't itself a call.
        for line in [1, 3, 4, 5] {
            let calls = runtime
                .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                    path: Some(path.into()),
                    line: Some(line),
                    column: column(line),
                    ..Default::default()
                })))
                .expect("session callers")
                .0;
            let sites = calls
                .matches
                .iter()
                .map(|hit| (hit.call_line, hit.call_column));
            assert_eq!(
                sites.collect::<Vec<_>>(),
                [3, 5, 6].map(|n| (Some(n), column(n)))
            );
            assert_eq!(calls.matches[1].source_symbol, "startEditing");
        }
        let outgoing = runtime
            .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                path: Some(path.into()),
                line: Some(4),
                column: Some(column_of(source, 4, "startEditing")),
                ..Default::default()
            })))
            .expect("calls in startEditing")
            .0;
        assert_eq!(outgoing.matches.len(), 2);
        for (call, line) in outgoing.matches.iter().zip([5, 6]) {
            assert_eq!(
                (call.call_line, call.call_column),
                (Some(line), column(line))
            );
            assert!(call.target_stable_symbol_id.is_some());
        }
    });
}

#[test]
fn kotlin_outgoing_targets_replay_the_selected_constructor_not_the_class() {
    let path = "src/main/kotlin/Types.kt";
    let types = concat!(
        "annotation class Inject\n",
        "class Ticket @Inject constructor(val id: Int)\n",
        "class Choice {\n",
        "    constructor(n: Int)\n",
        "    constructor(s: String)\n",
        "}\n",
        "class Ready\n",
    );
    let client = "fun makeTickets(t: Ticket) { Ticket(1); Choice(1); Choice(\"x\"); Ready() }\n";
    let files = [(path, types), ("src/test/kotlin/ClientTest.kt", client)];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let search = SearchSymbolParams {
            query: "makeTickets".to_owned(),
            path_class: Some(crate::mcp::types::SearchSymbolPathClass::Support),
            ..Default::default()
        };
        let found = runtime
            .block_on(server.search_symbol(Parameters(search)))
            .expect("caller")
            .0;
        let outgoing = runtime
            .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                target: found.matches[0].target_ref.clone(),
                ..Default::default()
            })))
            .expect("calls in makeTickets")
            .0;
        let incoming = |target| {
            runtime
                .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                    target,
                    ..Default::default()
                })))
                .expect("callers")
                .0
                .matches
        };
        let expected = [
            ("Ticket(1)", 2, "constructor"),
            ("Choice(1)", 4, "constructor"),
            ("Choice(\"x\")", 5, "constructor"),
            ("Ready()", 7, "class"),
        ];
        assert_eq!(outgoing.matches.len(), expected.len());
        for (call, (text, line, kind)) in outgoing.matches.iter().zip(expected) {
            let column = column_of(client, 1, text);
            assert_eq!(call.call_column, Some(column));
            let definition = runtime
                .block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                    target: call.target_ref.clone(),
                    ..Default::default()
                })))
                .expect("follow the outgoing target")
                .0;
            assert_eq!(definition.matches.len(), 1);
            let hit = &definition.matches[0];
            assert_eq!(hit.path, path);
            assert_eq!((hit.line, hit.kind.as_deref()), (line, Some(kind)));
            assert_eq!((call.line, call.column), (hit.line, hit.column));
            if kind == "constructor" {
                assert_eq!(hit.column, column_of(types, line, "constructor"));
                assert!(call.target_stable_symbol_id.is_some());
                assert_eq!(call.target_stable_symbol_id, hit.stable_symbol_id);
            }
            let callers = incoming(call.target_ref.clone());
            assert_eq!(callers.len(), 1);
            assert_eq!(callers[0].call_column, Some(column));
        }
        // The type annotation is a second class reference, not a constructor use.
        let references = |params| {
            runtime
                .block_on(server.find_references(Parameters(FindReferencesParams {
                    include_definition: Some(false),
                    ..params
                })))
                .expect("references")
                .0
                .matches
        };
        let constructor = references(FindReferencesParams {
            target: outgoing.matches[0].target_ref.clone(),
            ..Default::default()
        });
        assert_eq!(constructor.len(), 1);
        assert_eq!(constructor[0].column, column_of(client, 1, "Ticket(1)"));
        let class = references(FindReferencesParams {
            path: Some(path.to_owned()),
            line: Some(2),
            column: Some(7),
            ..Default::default()
        });
        assert_eq!(class.len(), 2);
        assert!(incoming(class[0].target_ref.clone()).is_empty());
    });
}
