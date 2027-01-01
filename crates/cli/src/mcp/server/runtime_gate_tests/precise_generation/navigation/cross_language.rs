//! Shared navigation rules for built-in resolvers when a cursor or search hit has
//! multiple plausible declarations or no resolved symbol.

use super::*;

#[test]
fn navigation_is_precise_without_a_tool() {
    let workspace_root = temp_workspace_root("own-lua-goose-index");
    let search_path = |directory: &str| format!("{{\"runtime.path\": [\"{directory}/?.lua\"]}}");
    let settings = workspace_root.join(".luarc.json");
    fs::write(&settings, search_path("one")).expect("failed to write fixture");
    for directory in ["one", "two"] {
        fs::create_dir(workspace_root.join(directory)).expect("failed to create a directory");
        let path = workspace_root.join(directory).join("part.lua");
        fs::write(path, "return { size = 1 }\n").expect("failed to write fixture");
    }
    for directory in ["store", "web"] {
        fs::create_dir(workspace_root.join(directory)).expect("failed to create a directory");
    }
    for (path, contents) in [
        ("part_size.lua", "return require(\"part\").size\n"),
        (
            "util.lua",
            "local M = {}\nfunction M.load(name)\nreturn name\nend\nreturn M\n",
        ),
        (
            "app.lua",
            "local util = require \"util\"\nlocal other = {}\nfunction other.load() end\n\
             local function run()\nutil.load \"a\"\nutil.load { 1 }\nother.load()\n\
             local late = require \"util\"\nreturn util.load, late\nend\nreturn run\n",
        ),
        (
            "main.goose",
            "struct Cat { age: i64 }\nstruct Dog { age: i64 }\nfn feed(c: Cat) {}\n\
             fn feed(d: Dog) {}\nfn main() {\nlet dog = Dog { age: 1 };\nfeed(dog);\n}\n",
        ),
        (
            "tsconfig.json",
            "{ \"compilerOptions\": { \"paths\": { \"@/*\": [\"./web/*\"] } } }\n",
        ),
        (
            "web/cart.ts",
            "export class Cart {\nclear() {}\n}\nexport class Shop {\nclear() {}\n\
             cart = new Cart();\n}\n",
        ),
        (
            "web/page.tsx",
            "import { Shop } from '@/cart';\nexport const Page = (props: { shop: Shop }) =>\n\
             <a onClick={() => props.shop.cart.clear()} />;\n",
        ),
        ("go.mod", "module example.com/app\n"),
        (
            "store/store.go",
            "package store\n\ntype Store struct{}\n\nfunc (Store) Load() {}\n",
        ),
        (
            "main.go",
            "package main\n\nimport \"example.com/app/store\"\n\ntype disk struct{}\n\n\
             func (disk) Load() {}\n\nfunc main() {\nvar s store.Store\ns.Load()\n\
             disk{}.Load()\n}\n",
        ),
        (
            "Shape.java",
            "package shapes;\n\npublic interface Shape {\n    int area();\n}\n",
        ),
        (
            "Square.kt",
            "package shapes\n\nclass Square(val side: Int) : Shape {\n\
             override fun area() = side * side\n}\n\nfun area(shape: Shape) = shape.area()\n",
        ),
        (
            "Main.java",
            "package shapes;\n\nclass Main {\n    int area(Square square) {\n\
             return square.area() + square.getSide() + SquareKt.area(square);\n}\n}\n",
        ),
    ] {
        fs::write(workspace_root.join(path), contents).expect("failed to write fixture");
    }
    // A Latin-1 `é` exercises invalid UTF-8 before a call on the same line.
    let old = b"-- caf\xe9\nlocal M = {}\nfunction M.play() end\n\
                local s = \"\xe9\" require(\"util\").load \"a\"\nreturn M\n";
    fs::write(workspace_root.join("old.lua"), old).expect("failed to write fixture");
    let play = "require(\"old\").play()\nrequire(\"util\").load \"a\"\n";
    fs::write(workspace_root.join("play.lua"), play).expect("failed to write fixture");
    let server = FriggMcpServer::new(
        FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
            .expect("workspace root must produce valid config"),
    );
    let workspace = server.known_workspaces().remove(0);
    server
        .adopt_workspace(&workspace, true)
        .expect("server should adopt known workspace");
    // Isolate built-in resolution from locally installed generators.
    let run = with_fake_precise_generator_path(&workspace_root, || {
        generate_for_command_line(&server, &workspace.repository_id, &[])
    });
    let details = run.generators.into_iter();
    let details = details.map(|item| (item.generator_id, item.summary.detail.unwrap_or_default()));
    assert_eq!(
        details.collect::<Vec<_>>(),
        [
            ("go".to_owned(), "files=2 read=3 resolved=2".to_owned()),
            (
                "typescript".to_owned(),
                "files=2 read=3 resolved=2".to_owned()
            ),
            ("kotlin".to_owned(), "files=3 read=3 resolved=3".to_owned()),
            ("lua".to_owned(), "files=7 read=8 resolved=7".to_owned()),
            ("goose".to_owned(), "files=1 read=1 resolved=1".to_owned()),
        ]
    );

    let runtime = tokio::runtime::Runtime::new().expect("runtime should start");
    macro_rules! ask {
        ($tool:ident, $params:ident, $path:expr, $line:expr, $column:expr) => {{
            let params = $params {
                path: Some($path.to_owned()),
                line: Some($line),
                column: Some($column),
                ..Default::default()
            };
            let response = runtime.block_on(server.$tool(Parameters(params)));
            response.expect("there should be an answer").0
        }};
    }
    let definition = |path: &str, line: usize, column: usize| {
        let response = ask!(go_to_definition, GoToDefinitionParams, path, line, column);
        let precise = response.matches.into_iter();
        let precise = precise.filter(|found| found.precision.as_deref() == Some("precise"));
        let places = precise.map(|found| format!("{}:{}", found.path, found.line));
        places.collect::<Vec<_>>()
    };
    // Lua and Goose each define two functions with the same name.
    assert_eq!(definition("app.lua", 5, 7), ["util.lua:2"]);
    assert_eq!(definition("app.lua", 7, 8), ["app.lua:3"]);
    assert_eq!(definition("main.goose", 7, 2), ["main.goose:4"]);
    assert_eq!(definition("main.goose", 6, 17), ["main.goose:2"]);
    assert_eq!(definition("play.lua", 1, 16), ["old.lua:3"]);
    assert_eq!(definition("main.go", 11, 3), ["store/store.go:5"]);
    assert_eq!(definition("main.go", 12, 8), ["main.go:7"]);
    assert_eq!(definition("web/page.tsx", 3, 36), ["web/cart.ts:2"]);
    assert_eq!(definition("Main.java", 5, 15), ["Square.kt:4"]);
    assert_eq!(definition("Main.java", 5, 31), ["Square.kt:3"]);
    assert_eq!(definition("Main.java", 5, 52), ["Square.kt:7"]);
    assert_eq!(definition("Square.kt", 7, 34), ["Shape.java:4"]);

    // Lua allows calls without parentheses, but `"util"` in `require "util"` is an argument.
    let calls = ask!(outgoing_calls, OutgoingCallsParams, "app.lua", 4, 17).matches;
    let calls = calls.into_iter().map(|call| (call.path, call.call_line));
    assert_eq!(
        calls.collect::<Vec<_>>(),
        [("app.lua", 7), ("util.lua", 5), ("util.lua", 6)]
            .map(|(path, line)| (path.to_owned(), Some(line)))
    );
    let callers = ask!(incoming_calls, IncomingCallsParams, "util.lua", 2, 12).matches;
    let callers = callers.into_iter();
    let callers = callers.map(|call| (call.source_symbol, call.call_line, call.relation));
    assert_eq!(
        callers.collect::<Vec<_>>(),
        [
            ("run", 5, "calls"),
            ("run", 6, "calls"),
            // Returning util.load on line 9 is not a call.
            // Top-level calls belong to the file.
            ("old.lua", 4, "calls"),
            ("play.lua", 2, "calls")
        ]
        .map(|(caller, line, relation)| (
            caller.to_owned(),
            Some(line),
            relation.to_owned()
        ))
    );
    let _ = fs::remove_dir_all(workspace_root);
}

#[test]
fn goose_and_rattle_unresolved_paths_suggest_matching_owners_when_available() {
    let path = "example.rt";
    let source = "fn run() { Queue::pop(); Alias::pop(); }";
    let queue = "pub struct Queue; impl Queue { pub fn pop() {} }";
    let wrapper = "namespace ui; fn pop() { backend::pop(); }";
    let backend = "namespace backend; fn pop() {}";
    let files = [
        (path, source),
        ("first.rt", queue),
        ("second.rt", queue),
        ("other.rt", "pub fn pop() {}"),
        ("example.rs", queue),
        ("ui.goose", wrapper),
        ("posix.goose", backend),
        ("windows.goose", backend),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        for (path, column, expected) in [
            (
                path,
                column_of(source, 1, "pop"),
                vec!["first.rt", "second.rt"],
            ),
            (
                path,
                source.rfind("pop").expect("alias") + 1,
                vec!["first.rt", "other.rt", "second.rt"],
            ),
            (
                "ui.goose",
                wrapper.rfind("pop").expect("backend call") + 1,
                vec!["posix.goose", "windows.goose"],
            ),
        ] {
            let cursor = json!({"path":path, "line":1, "column":column});
            for (tool, answer) in navigation_answers(server, &cursor) {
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
                    .expect("candidates")
                    .0;
                let mut paths: Vec<_> = results.matches.iter().map(|m| m.path.as_str()).collect();
                paths.sort_unstable();
                assert_eq!(paths, expected);
            }
        }
    });
}

#[test]
fn shared_reference_choices_preserve_kotlin_imports_and_goose_dispatch() {
    let files = [
        (
            "Props.kt",
            "package props\nval String.code get() = length\nval Int.code get() = this\n",
        ),
        (
            "Functions.kt",
            "package props\nfun pick(x: String) = x\nfun pick(x: Int) = x\n",
        ),
        (
            "App.kt",
            "package app\nimport props.code\nimport props.pick\nfun read(x: String) = x.code\n",
        ),
        (
            "main.goose",
            "enum Shape { Circle, Dot }\nfn area(x: Shape.Circle) -> i64 { 1 }\nfn area(x: Shape.Dot) -> i64 { 0 }\nfn show(x: Shape) -> i64 { area(x) }\n",
        ),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        for (path, line, name, file) in [
            ("App.kt", 2, "code", "Props.kt"),
            ("App.kt", 3, "pick", "Functions.kt"),
            ("main.goose", 4, "area", "main.goose"),
        ] {
            let hits = runtime
                .block_on(
                    server.search_text(Parameters(crate::mcp::types::SearchTextParams {
                        query: name.into(),
                        ..Default::default()
                    })),
                )
                .expect("shared name")
                .0;
            let hit = hits
                .matches
                .iter()
                .find(|m| m.path == path && m.line == line)
                .expect("reference");
            for question in [
                json!({"target":hit.target_ref}),
                json!({"path":path,"line":line,"column":hit.column,"symbol":name}),
            ] {
                for (tool, answer) in navigation_answers(server, &question) {
                    let selection = &answer["target_selection"];
                    assert_eq!(
                        selection["status"], "disambiguation_required",
                        "{tool} {path}: {selection}"
                    );
                    let choices = selection["candidates"].as_array().expect("choices");
                    assert_eq!(choices.len(), 2);
                    let locations = choices
                        .iter()
                        .map(|c| (c["path"].as_str(), c["line"].as_u64()))
                        .collect::<BTreeSet<_>>();
                    assert_eq!(
                        locations,
                        BTreeSet::from([(Some(file), Some(2)), (Some(file), Some(3))])
                    );
                }
            }
        }
    });
}

/// An unresolved field or type must not select the enclosing function.
#[test]
fn an_open_name_is_not_answered_with_the_function_around_it() {
    let questions = [
        ("src/lib.rs", 2, Some("empty")),
        ("src/lib.rs", 3, Some("size")),
        ("src/lib.rs", 3, Some("let")),
        ("src/lib.rs", 3, None),
        ("src/lib.rs", 9, Some("Self")),
        ("src/lib.rs", 21, Some("Self")),
        ("main.goose", 3, Some("Pixel")),
        ("main.goose", 3, Some("fn")),
        ("run.lua", 2, Some("display")),
        ("ui.nim", 3, Some("refresh")),
        ("resources/views/cart.blade.php", 1, Some("x-price.missing")),
        ("resources/views/cart.blade.php", 1, Some("price.missing")),
        ("resources/views/cart.blade.php", 2, Some("refresh")),
        ("resources/views/cart.blade.php", 3, Some("refresh")),
        ("resources/views/cart.blade.php", 4, Some("maxWidth")),
    ];
    ask_beside_open_names(&questions, |question, tool, answer| {
        let selection = &answer["target_selection"];
        match question {
            (
                _,
                _,
                Some(
                    name @ ("empty" | "size" | "Self" | "Pixel" | "price.missing"
                    | "x-price.missing" | "display" | "refresh" | "maxWidth"),
                ),
            ) => {
                let name = name.strip_prefix("x-").unwrap_or(name);
                assert_eq!(answer["mode"], "heuristic_no_precise", "{tool} {name}");
                assert_eq!(answer["matches"], json!([]), "{tool} {name}");
                assert_eq!(selection["status"], "unresolved", "{tool} {name}");
                assert_eq!(selection["symbol_query"], name, "{tool}");
                if name == "display" && matches!(tool, "go_to_definition" | "find_declarations") {
                    let actions = &answer["next_actions"];
                    assert_eq!(actions[0]["tool"], "search_symbol");
                    assert_eq!(actions[0]["arguments"]["query"], name);
                    assert_eq!(actions[1]["tool"], "search_text");
                    assert_eq!(
                        actions[1]["arguments"]["repository_id"],
                        actions[0]["arguments"]["repository_id"]
                    );
                }
            }
            (path, ..) => {
                assert_eq!(selection["status"], "resolved", "{tool} {question:?}");
                let around = match path {
                    "main.goose" => "unused",
                    _ => "run",
                };
                if tool == "go_to_definition" {
                    assert_eq!(answer["matches"][0]["symbol"], around, "{question:?}");
                }
            }
        }
    });
}
