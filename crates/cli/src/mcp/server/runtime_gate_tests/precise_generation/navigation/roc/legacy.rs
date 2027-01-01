//! Legacy Roc outline and call recovery when indentation separates declarations
//! that the parser groups into a single block.

use super::*;

#[test]
fn roc_legacy_tuple_call_stays_with_the_decoder_before_the_next_declaration() {
    use crate::mcp::types::DocumentSymbolsParams;

    let source = r#"interface Wire exposes [decode] imports []
make = \(a, b) -> a
decode = Reader.run
    \bytes, @Wire {} ->
        when bytes is
            [a, b, ..] -> { result: Ok (make (a, b)), rest: List.dropFirst bytes 2 }
            _ -> { result: Err Short, rest: bytes }

other = \(a, b) -> b
"#;
    let path = "Wire.roc";
    with_indexed_files(&[(path, source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let outline = runtime
            .block_on(server.document_symbols(Parameters(DocumentSymbolsParams {
                path: path.into(),
                ..Default::default()
            })))
            .expect("outline")
            .0;
        assert!(!outline.symbols.iter().any(|row| row.symbol == "result"));
        for (name, kind, start, end) in [("decode", "const", 3, 7), ("other", "function", 9, 9)] {
            let row = outline
                .symbols
                .iter()
                .find(|row| row.symbol == name)
                .expect("decoder declaration");
            assert_eq!(row.kind, kind);
            assert_eq!((row.line, row.column, row.end_line), (start, 1, Some(end)));
        }
        let callers = runtime
            .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                path: Some(path.into()),
                line: Some(2),
                column: Some(1),
                ..Default::default()
            })))
            .expect("callers")
            .0;
        assert_eq!(callers.matches.len(), 1);
        let call = &callers.matches[0];
        assert_eq!((call.source_symbol.as_str(), call.line), ("decode", 3));
        assert_eq!((call.call_line, call.call_column), (Some(6), Some(41)));
        let outgoing = runtime
            .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                path: Some(path.into()),
                line: Some(3),
                column: Some(1),
                ..Default::default()
            })))
            .expect("decoder calls")
            .0;
        assert_eq!(outgoing.matches[0].target_symbol, "make");
        assert!(!outgoing.completeness.complete);
    });
}

#[test]
fn roc_wildcard_arm_preserves_the_next_outline_and_both_files_references() {
    use crate::mcp::types::{DocumentSymbolsParams, SearchSymbolPathClass};

    let source = r#"app "route" packages { pf: "https://example.org/pf" } imports [Pages] provides [main] to pf
main = \req ->
    when path req is
        ["rows"] -> select rows
        ["404"] -> missing
        [""] -> Pages.index { rows, } |> send
        _ -> missing

rows = [
    42,
]
missing = Task.ok { status: 404 }
send = \body -> Task.ok body
"#;
    let files = [("app/server.roc", source), ("docs/app/server.roc", source)];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let search = runtime
            .block_on(server.search_symbol(Parameters(SearchSymbolParams {
                query: "rows".into(),
                path_class: Some(SearchSymbolPathClass::Any),
                ..Default::default()
            })))
            .expect("indexed values")
            .0;
        assert_eq!(search.matches.len(), 2);
        for (path, _) in files {
            let outline = runtime
                .block_on(server.document_symbols(Parameters(DocumentSymbolsParams {
                    path: path.into(),
                    ..Default::default()
                })))
                .expect("live outline")
                .0;
            assert!(!outline.completeness.complete);
            let rows = outline
                .symbols
                .iter()
                .find(|s| s.symbol == "rows")
                .expect("rows");
            assert_eq!(
                (rows.kind.as_str(), rows.line, rows.column, rows.end_line),
                ("const", 9, 1, Some(11))
            );
            let indexed = search
                .matches
                .iter()
                .find(|s| s.path == path)
                .expect("same file");
            assert!(rows.stable_symbol_id.is_some());
            assert_eq!(indexed.stable_symbol_id, rows.stable_symbol_id);
            for (line, target, expected) in [
                (Some(9), None, [(4, 28), (6, 31)]),
                (None, indexed.target_ref.clone(), [(4, 28), (6, 31)]),
                (Some(12), None, [(5, 20), (7, 14)]),
            ] {
                let refs = runtime
                    .block_on(server.find_references(Parameters(FindReferencesParams {
                        target,
                        path: line.map(|_| path.into()),
                        line,
                        column: line.map(|_| 1),
                        include_definition: Some(false),
                        ..Default::default()
                    })))
                    .expect("same-file references")
                    .0;
                assert_eq!(refs.mode, NavigationMode::Precise);
                let sites = refs
                    .matches
                    .iter()
                    .map(|row| (row.path.as_str(), row.line, row.column));
                assert_eq!(
                    sites.collect::<Vec<_>>(),
                    expected.map(|(l, c)| (path, l, c))
                );
            }
        }
    });
}

#[test]
fn roc_legacy_record_update_keeps_lost_lambda_names_and_outlines_in_their_file() {
    use crate::mcp::types::DocumentSymbolsParams;

    // Recovery swallows `choose` into a field annotation and `generate` into
    // the infix expression in `src`. Neither name has an identifier node.
    let source = r#"app "sim" packages { pf: "https://example.org/sim" } imports [Queue, PrioQueue] provides [dispatch] to pf
dispatch = \w, id ->
    when id is
        Start p -> generate w p
        Next p -> choose w p
reset = \w, p ->
    x = 0
    { w &
        time: x,
        patient: p,
    }
choose = \{ xs, seed }, id ->
    n = List.len xs
    if n < 2 then
        Err Empty
    else
        partner =
            when Queue.getAt xs id is
                Ok patient -> patient
                Err OutOfBounds -> crash "bad"
        src = Queue.find xs (\x -> x.id == id)
        when src is
            Err NotFound -> Err Empty
            Ok x -> Ok x
check = \x ->
    when x is
        _ -> x
generate = \w, id ->
    { time, events } = w
    later = events |> PrioQueue.enqueue id
    { w & events: later }
example = """
ghost = \a, b -> a
"""
# fiction = \a -> a
finish = \x -> x
"#;
    let copy = source.replace("\nchoose =", "\n\nchoose =");
    let queue = "interface Queue exposes [getAt, find] imports []\ngetAt = \\q, id -> q\nfind = \\q, f -> q\n";
    let files = [
        ("sim/main.roc", source),
        ("docs/sim/main.roc", copy.as_str()),
        ("sim/Queue.roc", queue),
        ("docs/sim/Queue.roc", queue),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        for (offset, (path, text)) in files.into_iter().take(2).enumerate() {
            let outline = runtime
                .block_on(server.document_symbols(Parameters(DocumentSymbolsParams {
                    path: path.into(),
                    ..Default::default()
                })))
                .expect("legacy outline")
                .0;
            let functions: Vec<_> = outline
                .symbols
                .iter()
                .filter(|item| item.kind == "function")
                .map(|item| (item.symbol.as_str(), item.line, item.end_line))
                .collect();
            assert_eq!(
                functions,
                [
                    ("dispatch", 2, Some(5)),
                    ("reset", 6, Some(11)),
                    ("choose", 12 + offset, Some(24 + offset)),
                    ("check", 25 + offset, Some(27 + offset)),
                    ("generate", 28 + offset, Some(31 + offset)),
                    ("finish", 36 + offset, Some(36 + offset)),
                ]
            );
            for (name, site, line) in [("generate", 4, 28), ("choose", 5, 12)] {
                let definition = runtime
                    .block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                        path: Some(path.into()),
                        line: Some(site),
                        column: Some(column_of(text, site, name)),
                        ..Default::default()
                    })))
                    .expect("recovered definition")
                    .0;
                assert_eq!(definition.mode, NavigationMode::Precise);
                assert_eq!(definition.matches.len(), 1);
                let hit = &definition.matches[0];
                assert_eq!(
                    (hit.path.as_str(), hit.line, hit.column),
                    (path, line + offset, 1)
                );
            }
            for (line, site) in [(2, 18), (3, 21)] {
                let incoming = runtime
                    .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                        path: Some(path.replace("main.roc", "Queue.roc")),
                        line: Some(line),
                        column: Some(1),
                        ..Default::default()
                    })))
                    .expect("legacy qualified call")
                    .0;
                assert_eq!(incoming.matches.len(), 1, "{path} {site}");
                let caller = &incoming.matches[0];
                assert_eq!(
                    (caller.path.as_str(), caller.line, caller.call_line),
                    (path, 12 + offset, Some(site + offset))
                );
            }
        }
    });
}

#[test]
fn roc_legacy_applications_belong_to_the_indented_caller_not_the_file() {
    let pages = r#"interface Pages exposes [blogPost, home, callback, detail, render] imports []
blogPost = \model -> model
home = \model -> model
callback = \model -> model
detail = \model -> model
render = \opts, x, y -> x
"#;
    let grouped = r#"app "demo" packages { pf: "https://example.org/package" }
    imports [Pages.{ render }]
    provides [show] to pf
show =
    when result is
        Ok right ->
            {} <- Out.line (Str.joinWith (render { color: Bool.true } left right) "\n") |> await
            Task.ok {}
        Err _ -> Task.err 1
"#;
    let app = r#"app "server"
    packages { pf: "https://example.org/web.tar.br" }
    imports [Pages]
    provides [main] to pf

main = \req ->
    when req is
        Ok post ->
            Pages.blogPost {
                post: Pages.detail { post, }, callback: Pages.callback,
            }
            |> success
        Err _ -> Pages.home { posts, }
        _ -> Pages.home

other = Pages.blogPost
hold = pass Pages.callback { post, }
success = \body -> body
"#;
    // Recovery flattens the functions after the multiline record update into its block.
    let nested = r#"app "sim" packages { pf: "https://example.org/sim" } imports [Queue, PrioQueue] provides [attempt] to pf
attempt = \w, p ->
    if w.ready > 0 then
        Ok (serve w p)
    else
        Err Full
serve = \w, p ->
    { time, events } = w
    { w &
        time: time,
        events: events,
    }
hold = \p ->
    held = pass Queue.enqueue p
    held
arrive = \w, p ->
    { events, waiting } = w
    when attempt w p is
        Ok done -> done
        Err Full ->
            next = Queue.enqueue waiting p
            later = events |> PrioQueue.enqueue p
            { w & events: later, waiting: next }
"#;
    let pipeline = r#"interface Parser exposes [parse] imports []
parse = \input ->
    { data: Str.toUtf8 input, line: 1 }
    |> skip
    |> parseNode # keep both stages
    |> Result.map \(node, _) -> [node]
skip : State -> State
skip = \state -> state
parseNode = \state -> Ok (state, state)
shadow = \skip -> { data: Str.toUtf8 x } |> skip
"#;
    let modern = "module [active, check]\nactive = True\ncheck = || if active { 1 } else { 2 }\n";
    let files = [
        ("server.roc", app),
        ("Pages.roc", pages),
        ("report.roc", grouped),
        ("sim.roc", nested),
        ("Parser.roc", pipeline),
        (
            "Queue.roc",
            "interface Queue exposes [enqueue] imports []\nenqueue = \\q, item -> q\n",
        ),
        (
            "PrioQueue.roc",
            "interface PrioQueue exposes [enqueue] imports []\nenqueue = \\q, item -> q\n",
        ),
        ("Modern.roc", modern),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let incoming = |path: &str, line| {
            runtime
                .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                    path: Some(path.into()),
                    line: Some(line),
                    column: Some(1),
                    ..Default::default()
                })))
                .expect("callers")
                .0
        };
        let main = [
            ("Pages.roc", 2, "blogPost", 9),
            ("Pages.roc", 5, "detail", 10),
            ("Pages.roc", 3, "home", 13),
            ("server.roc", 18, "success", 12),
        ];
        let arrive = [
            ("sim.roc", 2, "attempt", 18),
            ("Queue.roc", 2, "enqueue", 21),
            ("PrioQueue.roc", 2, "enqueue", 22),
        ];
        let parse = [
            ("Parser.roc", 8, "skip", 4),
            ("Parser.roc", 9, "parseNode", 5),
        ];
        for (file, source, owner, start, sites) in [
            ("server.roc", app, "main", 6, &main[..]),
            ("sim.roc", nested, "arrive", 16, &arrive[..]),
            ("Parser.roc", pipeline, "parse", 2, &parse[..]),
        ] {
            let outgoing = runtime
                .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                    path: Some(file.into()),
                    line: Some(start),
                    column: Some(1),
                    ..Default::default()
                })))
                .expect("outgoing calls")
                .0;
            assert_eq!(outgoing.mode, NavigationMode::Precise);
            assert_eq!(outgoing.matches.len(), sites.len());
            for &(path, line, name, site) in sites {
                let callers = incoming(path, line);
                // The second `skip` is a shadowing parameter in a damaged lambda.
                if name == "skip" {
                    assert_eq!(callers.mode, NavigationMode::PrecisePartial);
                    assert!(!callers.completeness.complete);
                } else {
                    assert_eq!(callers.mode, NavigationMode::Precise);
                }
                assert_eq!(callers.matches.len(), 1);
                let caller = &callers.matches[0];
                assert_eq!((caller.source_symbol.as_str(), caller.line), (owner, start));
                let call = outgoing
                    .matches
                    .iter()
                    .find(|hit| hit.target_symbol == name && hit.path == path)
                    .expect("outgoing edge");
                assert_eq!(call.line, line);
                for edge in [caller, call] {
                    assert_eq!(edge.call_line, Some(site));
                    assert_eq!(edge.call_column, Some(column_of(source, site, name)));
                }
            }
        }
        let passed = incoming("Pages.roc", 4);
        assert!(passed.matches.is_empty());
        assert_eq!(passed.mode, NavigationMode::PrecisePartial);
        assert!(!passed.completeness.complete);
        let render = incoming("Pages.roc", 6);
        assert_eq!(render.matches.len(), 1);
        let site = &render.matches[0];
        assert_eq!(site.source_symbol, "show");
        assert_eq!(site.call_line, Some(7));
        assert_eq!(site.call_column, Some(column_of(grouped, 7, "render")));
        let nested = incoming("sim.roc", 7);
        assert_eq!(nested.matches.len(), 1);
        assert_eq!(nested.matches[0].source_symbol, "attempt");
        assert_eq!(nested.matches[0].call_line, Some(4));
        let condition = incoming("Modern.roc", 2);
        assert!(condition.matches.is_empty());
        assert!(condition.completeness.complete);
    });
}

#[test]
fn roc_legacy_nested_calls_preserve_the_line_head_and_each_application() {
    let source = r#"interface Compare exposes [compare] imports []
compare = \x, y ->
    left = List.prepend (prepare x) first
    right = List.prepend (prepare y) first
    finish (combine left right) left right (List.len x) (List.len y)
prepare = \items -> items
combine = \a, b -> (a, b)
finish = \table, a, b, i, j -> table
pass = \x -> List.map prepare (prepare x)
resume = \xs, ys ->
    if List.first xs == Ok '^' then
        combine (List.dropFirst xs 1) ys
    else
        when List.first xs is
            Ok c if c == '.' ->
                combine xs ys
            _ -> combine
"#;
    with_indexed_files(&[("Compare.roc", source)], |server| {
        let outgoing = |line| {
            let answers = navigation_answers(
                server,
                &json!({"path":"Compare.roc","line":line,"column":1}),
            );
            let mut calls = answers[5].1["matches"]
                .as_array()
                .expect("calls")
                .iter()
                .map(|row| {
                    (
                        row["call_line"].as_u64(),
                        row["call_column"].as_u64(),
                        row["target_symbol"].clone(),
                    )
                })
                .collect::<Vec<_>>();
            calls.sort_by_key(|row| (row.0, row.1));
            calls
        };
        assert_eq!(
            outgoing(2),
            [
                (Some(3), Some(26), json!("prepare")),
                (Some(4), Some(27), json!("prepare")),
                (Some(5), Some(5), json!("finish")),
                (Some(5), Some(13), json!("combine")),
            ]
        );
        assert_eq!(outgoing(9), [(Some(9), Some(32), json!("prepare"))]);
        assert_eq!(
            outgoing(10),
            [
                (Some(12), Some(9), json!("combine")),
                (Some(16), Some(17), json!("combine")),
            ]
        );
    });
}

#[test]
fn roc_legacy_record_fields_keep_each_recursive_call_but_not_a_passed_value() {
    let source = r#"interface Tree exposes [fold] imports []
fold = \xs ->
    { xs, left: fold left, right: fold right, callback: fold }
"#;
    with_indexed_files(&[("Tree.roc", source)], |server| {
        let answers = navigation_answers(server, &json!({"path":"Tree.roc","line":2,"column":1}));
        for index in [4, 5] {
            let mut sites = answers[index].1["matches"]
                .as_array()
                .expect("calls")
                .iter()
                .map(|hit| (hit["call_line"].as_u64(), hit["call_column"].as_u64()))
                .collect::<Vec<_>>();
            sites.sort_unstable();
            assert_eq!(sites, [(Some(3), Some(17)), (Some(3), Some(35))]);
        }
    });
}

#[test]
fn roc_legacy_templates_call_only_the_heads_of_evaluated_interpolations() {
    let source = r#"interface Template exposes [emit] imports []
render = \value -> value
keep = \f, x -> x
emit = \left, right ->
    """
    render left
    \$(render right)
    $(render) $(keep render left)
    $(keep render (right))
    $(render left) $(render right)
    """
"#;
    with_indexed_files(&[("Template.roc", source)], |server| {
        let at = |line| {
            navigation_answers(
                server,
                &json!({"path":"Template.roc","line":line,"column":1}),
            )
        };
        let render = at(2);
        let emit = at(4);
        let sites = [
            ("render", 10, 7),
            ("render", 10, 22),
            ("keep", 8, 17),
            ("keep", 9, 7),
        ];
        for (answer, expected) in [(&render[4].1, &sites[..2]), (&emit[5].1, &sites[..])] {
            let calls = answer["matches"].as_array().expect("calls");
            assert_eq!(calls.len(), expected.len());
            for &(name, line, column) in expected {
                assert!(calls.iter().any(|hit| hit["source_symbol"] == "emit"
                    && hit["target_symbol"] == name
                    && hit["call_line"] == line
                    && hit["call_column"] == column));
            }
        }
    });
}

#[test]
fn roc_legacy_boolean_calls_need_an_argument_and_an_unshadowed_target() {
    let source = r#"interface Checks exposes [accept] imports []
accept = \item -> item == 0 || test item
check = \item -> test item && allow item || item == 2
shadow = \test -> item == 0 || test item
pass = \item -> item == 0 || apply test item
test = \n -> n == 1
allow = \n -> n != 3
same = \x, y ->
    if test x == test y then Yes else No
bare = \x ->
    if x == test then Yes else No
"#;
    with_indexed_files(&[("Checks.roc", source)], |server| {
        let at =
            |line| navigation_answers(server, &json!({"path":"Checks.roc","line":line,"column":1}));
        let test = at(6);
        let mut callers = test[4].1["matches"]
            .as_array()
            .expect("incoming")
            .iter()
            .map(|row| row["source_symbol"].as_str().expect("caller"))
            .collect::<Vec<_>>();
        callers.sort_unstable();
        assert_eq!(callers, ["accept", "check", "same", "same"]);
        let check = at(3);
        let calls = check[5].1["matches"].as_array().expect("outgoing");
        assert_eq!(calls.len(), 2);
        assert!(
            calls
                .iter()
                .any(|row| row["target_symbol"] == "allow" && row["call_column"] == 31)
        );
    });
}

#[test]
fn roc_legacy_piped_list_keeps_both_calls_to_the_same_function() {
    let source = r#"interface Parser exposes [run] imports []
run =
    (x, y) <- get field (choose [decode "a", decode "b"])
        |> finish
    x
choose = \items -> items
decode = \s -> s
"#;
    with_indexed_files(&[("Parser.roc", source)], |server| {
        let at =
            |line| navigation_answers(server, &json!({"path":"Parser.roc","line":line,"column":1}));
        let run = at(2);
        let decode = at(7);
        let outgoing = run[5].1["matches"].as_array().expect("outgoing");
        let incoming = decode[4].1["matches"].as_array().expect("incoming");
        assert_eq!(incoming.len(), 2);
        assert!(outgoing.iter().any(|hit| hit["target_symbol"] == "choose"));
        let list = source.lines().nth(2).expect("list application");
        for (offset, _) in list.match_indices("decode") {
            for calls in [incoming, outgoing] {
                assert!(calls.iter().any(|hit| hit["source_symbol"] == "run"
                    && hit["target_symbol"] == "decode"
                    && hit["call_line"] == 3
                    && hit["call_column"] == offset + 1));
            }
        }
    });
}

#[test]
fn roc_legacy_tuple_arguments_are_references_not_calls() {
    let source = r#"interface Window exposes [run] imports []
run = \items ->
    when items is
        Ok elements ->
            when elements is
                _ ->
                    prevRange = (start, idx - 1)
                    updated = List.concat elements prevRange
                    if done then
                        (List.append updated (idx, idx), idx)
                    else
                        (updated, idx)
        _ -> ([], idx)
"#;
    with_indexed_files(&[("Window.roc", source)], |server| {
        let local = navigation_answers(server, &json!({"path":"Window.roc","line":8,"column":21}));
        let refs = local[2].1["matches"].as_array().expect("references");
        assert!(refs.iter().any(|site| site["line"] == 10));
        assert_eq!(local[4].1["matches"], json!([]));
        assert_eq!(local[4].1["completeness"]["complete"], true);
        let run = navigation_answers(server, &json!({"path":"Window.roc","line":2,"column":1}));
        assert!(
            !run[5].1["matches"]
                .as_array()
                .expect("outgoing calls")
                .iter()
                .any(|call| call["target_symbol"] == "updated")
        );
    });
}

#[test]
fn roc_legacy_recursive_calls_in_conditional_arms_are_visible_both_ways() {
    let source = r#"interface Traverse exposes [walk] imports []
walk = \items, i, j ->
    if i > 0 then
        Seq.push (walk items (i - 1) j) { item: i }
    else if j > 0 then
        Seq.push (walk items i (j - 1)) { item: j }
    else
        []
"#;
    with_indexed_files(&[("Traverse.roc", source)], |server| {
        let q = json!({"path":"Traverse.roc","line":2,"column":1});
        for (tool, answer) in navigation_answers(server, &q) {
            if matches!(tool, "incoming_calls" | "outgoing_calls") {
                let calls = answer["matches"].as_array().expect("recursive calls");
                let sites: Vec<_> = calls
                    .iter()
                    .map(|c| (&c["call_line"], &c["call_column"]))
                    .collect();
                assert_eq!(
                    sites,
                    [(&json!(4), &json!(19)), (&json!(6), &json!(19))],
                    "{tool}"
                );
            }
        }
    });
}

#[test]
fn roc_legacy_local_recursion_stays_separate_from_the_match_entry() {
    let source = r#"interface Retry exposes [run] imports []
run = \state, step, limit ->
    again : state -> (state, U64)
    again = \s ->
        (next, n) = step s
        if n > limit then
            again next
        else
            (next, n)
    when limit is
        0 -> (state, 0)
        _ -> again state
collect = \first, last ->
    advance = \current ->
        advance current
    advance first
repeat = \step ->
    advance = \item, values ->
        when step item is
            Stop -> values
            More m -> advance m.rest (List.append values m.val)
    \input -> advance input []
"#;
    with_indexed_files(&[("Retry.roc", source)], |server| {
        let calls = |line, column, tool: usize| {
            let answers = navigation_answers(
                server,
                &json!({"path":"Retry.roc","line":line,"column":column}),
            );
            let mut sites = answers[tool].1["matches"]
                .as_array()
                .expect("calls")
                .iter()
                .map(|row| json!([row["source_symbol"], row["target_symbol"], row["call_line"]]))
                .collect::<Vec<_>>();
            sites.sort_by_key(|row| row[2].as_u64());
            sites
        };
        let retry = json!(["again", "again", 7]);
        let entry = json!(["run", "again", 12]);
        assert_eq!(calls(4, 5, 4), [retry.clone(), entry.clone()]);
        assert_eq!(calls(4, 5, 5), [json!(["again", "step", 5]), retry]);
        assert_eq!(calls(2, 1, 5), [entry]);
        assert_eq!(calls(14, 5, 5), [json!(["advance", "advance", 15])]);
        assert_eq!(calls(13, 1, 5), [json!(["collect", "advance", 16])]);
        let inner = json!(["advance", "advance", 21]);
        let outer = json!(["repeat", "advance", 22]);
        assert_eq!(calls(18, 5, 4), [inner.clone(), outer.clone()]);
        assert_eq!(calls(18, 5, 5), [inner]);
        assert_eq!(calls(17, 1, 5), [outer]);
    });
}

#[test]
fn roc_legacy_continuation_keeps_the_outline_and_passes_the_handler_without_calling_it() {
    use crate::mcp::types::DocumentSymbolsParams;

    let source = r#"app "demo" packages { pf: "https://example.org/task" } imports [pf.Task] provides [main] to pf
log = \msg, val -> appendToFile "x" msg
appendToFile = \path, msg ->
    newBytes = Str.toUtf8 msg
    Task.await (File.readBytes path) \existingBytes ->
        File.writeBytes path (List.concat newBytes existingBytes)

main =
    Task.onErr
        (log "value" 42)
        handleErr

handleErr = \err ->
    Stdout.line "error"
"#;
    let files = [
        ("logger/main.roc", source),
        ("docs/logger/main.roc", source),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        for (path, _) in files {
            let outline = runtime
                .block_on(server.document_symbols(Parameters(DocumentSymbolsParams {
                    path: path.into(),
                    ..Default::default()
                })))
                .expect("outline after continuation")
                .0;
            let symbols = outline.symbols.iter().map(|s| {
                (
                    s.symbol.as_str(),
                    s.kind.as_str(),
                    s.line,
                    s.column,
                    s.end_line,
                )
            });
            assert_eq!(
                symbols.collect::<Vec<_>>(),
                [
                    ("log", "function", 2, 1, Some(2)),
                    ("appendToFile", "function", 3, 1, Some(6)),
                    ("main", "const", 8, 1, Some(11)),
                    ("handleErr", "function", 13, 1, Some(14)),
                ]
            );
            let query = json!({"path":path,"line":11,"column":9});
            let answers: BTreeMap<_, _> = navigation_answers(server, &query).into_iter().collect();
            let definition = &answers["go_to_definition"];
            assert_eq!(definition["mode"], "precise");
            let hits = definition["matches"]
                .as_array()
                .expect("handler definition");
            assert_eq!(hits.len(), 1);
            assert_eq!(hits[0]["path"], path);
            assert_eq!(hits[0]["line"], 13);
            assert_eq!(hits[0]["column"], 1);
            assert_eq!(
                answers["incoming_calls"]["matches"],
                json!([]),
                "handler is an argument"
            );
            let main = navigation_answers(server, &json!({"path":path,"line":8,"column":1}));
            let log = navigation_answers(server, &json!({"path":path,"line":10,"column":10}));
            for result in [&main[5].1, &log[4].1] {
                let calls = result["matches"].as_array().expect("logger calls");
                assert_eq!(calls.len(), 1, "{result}");
                assert_eq!(calls[0]["source_symbol"], "main");
                assert_eq!(calls[0]["target_symbol"], "log");
                assert_eq!(calls[0]["call_path"], path);
                assert_eq!(calls[0]["call_line"], 10);
                assert_eq!(calls[0]["call_column"], 10);
            }
        }
    });
}

#[test]
fn roc_legacy_value_owns_the_nested_call_after_its_first_expression() {
    let source = r#"interface Demo exposes [job] imports [Task]
log = \msg, val -> val
job =
    log "first"
    Task.onErr
        (log "second" 42)
        handler
handler = \err -> log "other" err
"#;
    with_indexed_files(&[("Demo.roc", source)], |server| {
        let job = navigation_answers(server, &json!({"path":"Demo.roc","line":3,"column":1}));
        let calls = job[5].1["matches"].as_array().expect("outgoing calls");
        let lines: Vec<_> = calls.iter().map(|c| &c["call_line"]).collect();
        assert_eq!(lines, [&json!(4), &json!(6)]);
    });
}

#[test]
fn roc_legacy_initializer_calls_accept_an_indented_multiline_literal() {
    let source = r#"interface Demo exposes [parse] imports []
parse = \text -> text
expect
    result = parse "short"
    result == "short"
expect
    result = parse
        """
        long
        """
    result == "long"
expect
    handler = parse
    "separate" == "separate"
expect
    result = apply parse
        "argument"
    result == "argument"
"#;
    with_indexed_files(&[("Demo.roc", source)], |server| {
        let answers = navigation_answers(server, &json!({"path":"Demo.roc","line":2,"column":1}));
        let calls = answers[4].1["matches"].as_array().expect("incoming calls");
        let lines: Vec<_> = calls.iter().map(|c| &c["call_line"]).collect();
        assert_eq!(lines, [&json!(4), &json!(7)]);
    });
}

#[test]
fn roc_legacy_local_initializers_belong_to_the_enclosing_value() {
    let steps = r#"interface Steps exposes [start, advance] imports []
start = \seed -> seed
advance = \state, f -> f state
"#;
    let source = r#"interface Demo exposes [job] imports [Steps]
job =
    seed = Steps.start 7
    sample seed Steps.advance 2
sample = \initial, f, count ->
    (first, x) = Steps.advance initial f
    (second, y) = Steps.advance first f
    (second, x, y)
"#;
    with_indexed_files(&[("Steps.roc", steps), ("Demo.roc", source)], |server| {
        for (line, caller, sites) in [(2, "job", &[3][..]), (3, "sample", &[6, 7][..])] {
            let answers =
                navigation_answers(server, &json!({"path":"Steps.roc","line":line,"column":1}));
            let calls = answers[4].1["matches"].as_array().expect("incoming calls");
            assert_eq!(calls.len(), sites.len(), "{calls:?}");
            for (call, site) in calls.iter().zip(sites) {
                assert_eq!(call["call_line"], *site);
                assert_eq!(call["source_symbol"], caller);
            }
        }
    });
}

#[test]
fn roc_legacy_backpasses_call_the_head_and_keep_the_indented_owner() {
    let steps = r#"interface Steps exposes [run, action] imports []
run = \label, callback, next -> next (callback label)
action = \value -> value
"#;
    let source = r#"interface Demo exposes [job] imports [Steps]
job =
    first <- Steps.run "build" Steps.action
    second <- Steps.run "test" Steps.action
    (item, tail) <- Steps.run "combine" Steps.action
    (body, _) <- Steps.run "package" Steps.action
    _ <- Steps.run "release" Steps.action
    second
other = Steps.run
"#;
    with_indexed_files(&[("Steps.roc", steps), ("Demo.roc", source)], |server| {
        let job = navigation_answers(server, &json!({"path":"Demo.roc","line":2,"column":1}));
        let run = navigation_answers(server, &json!({"path":"Steps.roc","line":2,"column":1}));
        for result in [&run[4].1, &job[5].1] {
            let calls = result["matches"].as_array().expect("step calls");
            assert_eq!(calls.len(), 5, "{result}");
            for (call, site) in calls.iter().zip(3..=7) {
                assert_eq!(call["source_symbol"], "job");
                assert_eq!(call["target_symbol"], "run");
                assert_eq!(call["call_line"], site);
                assert_eq!(call["call_column"], column_of(source, site, "run"));
            }
        }
    });
}
