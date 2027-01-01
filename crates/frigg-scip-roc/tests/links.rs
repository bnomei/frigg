//! Roc name resolution across modules and local scopes. Legacy syntax cases
//! check which references survive parser errors and which must stay open.

use std::collections::BTreeMap;
use std::fmt::Write;

use frigg_scip::check::{self, Run, Texts, run};
use frigg_scip::{File, Guess, Language, OUTSIDE_PREFIX, update};
use frigg_scip_roc::Roc;

fn texts(files: &[(&str, &str)]) -> Texts {
    let files = files.iter();
    files
        .map(|(path, text)| ((*path).to_owned(), (*text).to_owned()))
        .collect()
}

fn resolve(files: &[(&str, &str)]) -> Run {
    let run = run(&Roc, &texts(files), None);
    assert_eq!(run.summary.unfinished, 0);
    run
}

fn resolve_without(files: &[(&str, &str)], unreadable: &[&str]) -> Run {
    let texts = texts(files);
    let files = texts.iter().map(|(path, text)| File {
        path: path.clone(),
        bytes: text.len() as u64,
        signature: 0,
    });
    let files = files.collect::<Vec<_>>();
    let mut documents = BTreeMap::new();
    let read = |path: &str| {
        let text = texts.get(path);
        text.filter(|_| !unreadable.contains(&path)).cloned()
    };
    let updated = update(
        &Roc,
        1,
        &files,
        read,
        None,
        |document| document,
        |path, document| {
            documents.extend(document.map(|document| (path.to_owned(), document)));
            Ok(())
        },
    );
    let (state, summary) = updated.expect("an update");
    Run {
        state,
        documents,
        summary,
    }
}

/// Group references by line, omitting external names. `?` marks open names;
/// `line:column` identifies a local declaration.
fn names(run: &Run, path: &str, lines: impl std::ops::RangeBounds<u32>) -> String {
    let document = &run.documents[path];
    let mut out = String::new();
    let mut last = 0;
    for occurrence in document.occurrences.iter().skip(1) {
        let line = occurrence.place.start_line + 1;
        let symbol = document.symbols[occurrence.symbol as usize].as_str();
        let is_outside = symbol.starts_with(OUTSIDE_PREFIX);
        if occurrence.is_definition || is_outside || !lines.contains(&line) {
            continue;
        }
        if line != last {
            let _ = write!(out, "\n{line}:");
            last = line;
        }
        let symbol = if symbol.starts_with("local ") {
            let mut all = document.occurrences.iter();
            let declared =
                all.find(|other| other.is_definition && other.symbol == occurrence.symbol);
            let place = declared.expect("a declaration").place;
            format!("{}:{}", place.start_line + 1, place.start_column)
        } else {
            match symbol.strip_prefix("frigg open roc . ") {
                Some(name) => format!("?{}", name.trim_end_matches('.').replace('`', "")),
                None => symbol.trim_start_matches("frigg roc . . ").replace('`', ""),
            }
        };
        let _ = write!(out, " {symbol}");
    }
    out.trim().to_owned()
}

#[test]
fn imports_lead_to_their_modules() {
    let run = resolve(&[
        (
            "app/main.roc",
            r#"app [main!] { pf: platform "../platform/main.roc", more: "../more/main.roc" }
import pf.Out
import more.Shapes exposing [Shape, area]
import Page
import parts/Button
import shared/Text as T

main! = |_| {
    Out.line!(T.title)
    _ = area(Shapes.square(3))
    shape : Shape
    shape = Shapes.square(4)
    _ = shape.size()
    Out.line!(Button.view(Page.Kind.Wide))
}
"#,
        ),
        (
            "app/Page.roc",
            r#"Page := [].{
    Kind := [Wide, Small]
}
"#,
        ),
        (
            "app/parts/Button.roc",
            r#"import ../Page

Button := [].{
    view : Page.Kind -> Str
    view = |kind| match kind {
        Wide => "wide"
        Small => "small"
    }
}
"#,
        ),
        (
            "app/shared/Text.roc",
            r#"Text := [].{
    title : Str
    title = "a"
}
"#,
        ),
        (
            "more/main.roc",
            r#"package [Shapes] {}
"#,
        ),
        (
            "more/Shapes.roc",
            r#"Shapes := [].{
    Shape := { side : U64 }.{
        size : Shape -> U64
        size = |shape| shape.side
    }
    square : U64 -> Shape
    square = |side| { side: side }
    area : Shape -> U64
    area = |shape| shape.side * shape.size()
}
"#,
        ),
        (
            "platform/main.roc",
            r#"platform ""
    requires {} { main! : {} => {} }
    exposes [Out]
    packages {}
    provides { "start": start! }
    hosted { "line": Out.line! }

import Out

start! : {} => {}
start! = |_| {
    Out.line!("start")
    main!({})
}
"#,
        ),
        (
            "platform/Out.roc",
            r#"Out := [].{
    line! : Str => {}
}
"#,
        ),
    ]);
    assert_eq!(
        names(&run, "app/main.roc", ..),
        "\
1: app/main/main!().
2: app/main/pf/ platform/Out/Out#
3: app/main/more/ more/Shapes/Shapes# more/Shapes/Shapes#Shape# more/Shapes/Shapes#area().
4: app/Page/Page#
5: app/parts/Button/Button#
6: app/shared/Text/Text# app/shared/Text/Text#
9: platform/Out/Out# platform/Out/Out#line!(). app/shared/Text/Text# app/shared/Text/Text#title.
10: more/Shapes/Shapes#area(). more/Shapes/Shapes# more/Shapes/Shapes#square().
11: 12:4 more/Shapes/Shapes#Shape#
12: more/Shapes/Shapes# more/Shapes/Shapes#square().
13: 12:4 more/Shapes/Shapes#Shape#size().
14: platform/Out/Out# platform/Out/Out#line!(). app/parts/Button/Button# \
app/parts/Button/Button#view(). app/Page/Page# app/Page/Page#Kind# app/Page/Page#Kind#Wide."
    );
    assert_eq!(
        names(&run, "app/parts/Button.roc", ..),
        "\
1: app/Page/Page#
4: app/parts/Button/Button#view(). app/Page/Page# app/Page/Page#Kind#
5: 5:12
6: app/Page/Page#Kind#Wide.
7: app/Page/Page#Kind#Small."
    );
    assert_eq!(names(&run, "more/main.roc", ..), "1: more/Shapes/Shapes#");
    assert_eq!(
        names(&run, "platform/main.roc", 3..=12),
        "\
3: platform/Out/Out#
5: platform/main/start!().
6: platform/Out/Out# platform/Out/Out#line!().
8: platform/Out/Out#
10: platform/main/start!().
12: platform/Out/Out# platform/Out/Out#line!()."
    );
}

#[test]
fn dotted_module_paths_require_an_import_and_an_exported_type() {
    let run = resolve(&[
        ("src/main.roc", "package [Pg.Result, Pg.Other] {}\n"),
        (
            "src/Pg/Result.roc",
            "module [RowField]\nimport Protocol.Backend\nRowField : Protocol.Backend.RowField\nHidden : Protocol.Backend.Private\n",
        ),
        (
            "src/Pg/Other.roc",
            "module [Other]\nOther : Protocol.Backend.RowField\n",
        ),
        (
            "src/Protocol/Backend.roc",
            "module [RowField]\nRowField : { name : Str }\nPrivate : U64\n",
        ),
    ]);
    assert_eq!(
        names(&run, "src/Pg/Result.roc", 3..=3),
        "3: src/Protocol/Backend/RowField#"
    );
    assert!(!names(&run, "src/Pg/Result.roc", 4..).contains("src/Protocol/Backend/"));
    assert!(!names(&run, "src/Pg/Other.roc", 2..).contains("src/Protocol/Backend/"));
}

#[test]
fn a_module_type_can_qualify_an_exported_sibling_through_a_local_alias() {
    let wrapper = "src/Pg/Cmd.roc";
    let run = resolve(&[
        ("src/main.roc", "package [Pg.Cmd] {}\n"),
        (
            wrapper,
            r#"module [Cmd, Binding]
import Cmd
Cmd a err : Cmd.Cmd a err
Binding := Cmd.Binding implements [Eq]
bind : Cmd a err, List Binding -> Cmd a err
Hidden : Cmd.Private
Unclear : Cmd.Duplicate
Other a err : Cmd.Cmd a err
NotImported : Other.Binding
"#,
        ),
        (
            "src/Cmd.roc",
            r#"module [Cmd, Binding, Duplicate]
Cmd a err := [Command a err]
Binding : [Null, Text Str]
Private : Str
Duplicate : Str
Duplicate : U64
"#,
        ),
    ]);
    assert_eq!(
        names(&run, wrapper, 4..),
        "\
4: src/Pg/Cmd/Cmd# src/Cmd/Binding#
5: src/Pg/Cmd/Cmd# src/Pg/Cmd/Binding# src/Pg/Cmd/Cmd# 5:11 5:13
6: src/Pg/Cmd/Cmd# ?Private
7: src/Pg/Cmd/Cmd# ?Duplicate
8: src/Pg/Cmd/Cmd# src/Cmd/Cmd# 8:6 8:8
9: src/Pg/Cmd/Other# ?Binding"
    );
}

#[test]
fn opaque_constructors_and_patterns_refer_to_the_local_wrapper_not_a_tag() {
    let run = resolve(&[
        (
            "Cmd.roc",
            "module [Cmd, Binding]\nCmd := []\nBinding : [Null]\n",
        ),
        (
            "Wrapper.roc",
            r#"module [Binding]
import Cmd
Binding := Cmd.Binding implements [Eq]
empty : Binding
empty = @Binding(Null)
unwrap = |@Binding(inner)| inner
wrap = @Binding
Choice : [Binding, AbsentTag]
plain : Choice
plain = Binding
unknown : Choice
unknown = @AbsentTag
Alias : Binding
invalid = (@Alias, @Cmd)
untyped = Binding
Repeated := U8
Repeated := U64
ambiguous = @Repeated(1)
"#,
        ),
    ]);
    assert_eq!(
        names(&run, "Wrapper.roc", 3..),
        "\
3: Cmd/Cmd# Cmd/Binding#
4: Wrapper/empty. Wrapper/Binding#
5: Wrapper/Binding# Cmd/Binding#Null.
6: Wrapper/Binding# 6:19
7: Wrapper/Binding#
9: Wrapper/plain. Wrapper/Choice#
10: Wrapper/Choice#Binding.
11: Wrapper/unknown. Wrapper/Choice#
12: ?AbsentTag
13: Wrapper/Binding#
14: ?Alias ?Cmd
15: ?Binding
18: ?Repeated"
    );
    assert!(!Roc.can_guess(&Guess {
        symbol: "frigg roc . . Wrapper/Choice#AbsentTag.",
        name: "AbsentTag",
        before: "unknown = @",
        written: "AbsentTag",
        after: "",
    }));
}

#[test]
fn a_final_when_expression_keeps_the_subject_and_each_branch_in_scope() {
    let source = "module [unpack]
Box := [A U8, B U8]
when = 1
unpack = |@Box(value)|
    when value is
        A(a) -> a
        B(b) -> b
";
    let run = resolve(&[("Box.roc", source)]);
    assert_eq!(
        names(&run, "Box.roc", 5..),
        "5: 4:15\n6: Box/Box#A. 6:10\n7: Box/Box#B. 7:10"
    );
}

#[test]
fn an_annotated_first_binding_keeps_the_lambda_parameters_in_scope() {
    let path = "Builder.roc";
    let code = "module [bind]
Parser a : a -> a
Builder a := { parser : Parser a }
set = |_, parser| @Builder({ parser })
bind : Builder a, (Parser a -> Parser b) -> Builder b
bind = |@Builder(builder), update|
    next : Parser b
    next = update(builder.parser)
    set(@Builder(builder), next)
";
    let run = resolve(&[(path, code)]);
    assert_eq!(
        names(&run, path, 7..),
        "\
7: 8:4 Builder/Parser# 5:38
8: 6:27 6:17 Builder/Builder#parser.
9: Builder/set(). Builder/Builder# 6:17 8:4"
    );
}

#[test]
fn a_closure_inside_an_opaque_constructor_captures_outer_parameters() {
    let run = resolve(&[(
        "M.roc",
        r#"Row : { name : Str }
Lookup := Row -> Str
make = |fn|
    |name|
        @Lookup(|f|
            when f.name == name is
                True -> fn(name)
                False -> name,
        )
broken = |name| @name
"#,
    )]);
    assert_eq!(
        names(&run, "M.roc", 6..),
        "\
6: 5:17 M/Row#name. 4:5
7: 3:8 4:5
8: 4:5
10: ?name"
    );
}

#[test]
fn exposed_types_link_the_header_import_and_uses_across_package_wrappers() {
    let result = "src/Pg/Result.roc";
    let mut files = texts(&[
        ("src/main.roc", "package [Pg.Cmd, Pg.Batch, Pg.Result] {}\n"),
        (
            result,
            "module [\n    CmdResult,\n    create,\n]\nCmdResult := U64\ncreate = @CmdResult\n",
        ),
        (
            "src/Pg/Batch.roc",
            "module [Batch]\nimport Batch\nBatch : Batch.Batch\n",
        ),
        (
            "src/Pg/Cmd.roc",
            "module [Cmd]\nimport Cmd\nimport Pg.Result exposing [CmdResult]\nCmd : Cmd.Cmd\nItem : CmdResult\n",
        ),
        (
            "src/Cmd.roc",
            "module [Cmd]\nimport Pg.Result exposing [CmdResult]\nCmd := CmdResult\n",
        ),
        (
            "src/Batch.roc",
            "module [Batch]\nimport Pg.Result exposing [CmdResult]\nBatch := { items : List CmdResult }\n",
        ),
        (
            "other/Pg/Result.roc",
            "module [CmdResult]\nCmdResult := Str\n",
        ),
    ]);
    let first = run(&Roc, &files, None);
    assert_eq!(first.summary.unfinished, 0);
    assert_eq!(
        names(&first, result, ..),
        "2: src/Pg/Result/CmdResult#\n3: src/Pg/Result/create.\n6: src/Pg/Result/CmdResult#"
    );
    // Removing just the export must invalidate both references in each unchanged caller.
    files.insert(
        result.to_owned(),
        files[result].replace("    CmdResult,\n", ""),
    );
    let next = run(&Roc, &files, Some(&first));
    assert_eq!(next.documents, run(&Roc, &files, None).documents);
    for (file, import, usage) in [
        ("src/Cmd.roc", 2, 3),
        ("src/Batch.roc", 2, 3),
        ("src/Pg/Cmd.roc", 3, 5),
    ] {
        for line in [import, usage] {
            assert!(names(&first, file, line..=line).ends_with("src/Pg/Result/CmdResult#"));
            assert!(names(&next, file, line..=line).ends_with("?CmdResult"));
        }
    }
}

#[test]
fn exposed_types_require_unique_declarations_and_agreeing_imports() {
    let run = resolve(&[
        ("main.roc", "package [Caller] {}\n"),
        (
            "Caller.roc",
            r#"module [Wire]
import Net.Wire exposing [
    Wire,
    Hidden,
    Duplicate,
    Both,
    Shadow,
]
import Other exposing [Both, Side]
import Net.Unlisted
Shadow : U64
Check : (Wire, Hidden, Duplicate, Both, Shadow, Omitted, Side, Unlisted)
"#,
        ),
        (
            "Net/Wire.roc",
            r#"module [Wire, Duplicate, Both, Shadow, Omitted]
Wire := []
Hidden : U8
Duplicate : U8
Duplicate : U16
Both : U8
Shadow : U8
Omitted : U8
"#,
        ),
        ("Net/Unlisted.roc", "module [Unlisted]\nUnlisted := []\n"),
        (
            "Other.roc",
            "module [Other, Both, Side]\nOther := []\nBoth : U64\nSide : U8\n",
        ),
    ]);
    assert_eq!(names(&run, "Caller.roc", 1..=1), "1: ?Wire");
    assert_eq!(
        names(&run, "Caller.roc", 3..=9),
        "\
3: Net/Wire/Wire#
4: ?Hidden
5: ?Duplicate
6: Net/Wire/Both#
7: Net/Wire/Shadow#
9: Other/Other# Other/Both# Other/Side#"
    );
    assert_eq!(
        names(&run, "Caller.roc", 12..),
        "12: Net/Wire/Wire# ?Hidden ?Duplicate ?Both Caller/Shadow# ?Omitted Other/Side# ?Unlisted"
    );
}

#[test]
fn exposing_a_dotted_module_links_only_unambiguous_exported_values() {
    let frontend = "src/Protocol/Frontend.roc";
    let run = resolve(&[
        ("src/main.roc", "package [Protocol.Frontend] {}\n"),
        (
            frontend,
            r#"module [encode]
import Bytes.Encode exposing [
    sequence,
    hidden,
    both,
]
import Other exposing [both]
encode = |_| sequence(sequence([]))
shadow = |sequence| sequence([])
check = (hidden, both, omitted)
"#,
        ),
        (
            "src/Bytes/Encode.roc",
            "module [sequence, both, omitted]\nsequence = |items| items\nhidden = 0\nboth = 1\nomitted = 2\n",
        ),
        ("src/Other.roc", "module [both]\nboth = 3\n"),
    ]);
    assert_eq!(
        names(&run, frontend, 3..=3),
        "3: src/Bytes/Encode/sequence()."
    );
    assert_eq!(
        names(&run, frontend, 8..),
        "\
8: src/Bytes/Encode/sequence(). src/Bytes/Encode/sequence().
9: 9:10
10: ?hidden ?both ?omitted"
    );
}

#[test]
fn a_module_can_qualify_its_own_exports_in_tests() {
    let path = "ui/Form.roc";
    let source = r#"module [combine, finish]
combine = |a, b, f| f(a, b)
finish = |data| data
hidden = |data| data
expect
    { Form.combine <-
        left: 1,
        right: 2,
    }
    |> Form.finish
expect Form.hidden(3) == 3
"#;
    let run = resolve(&[(path, source)]);
    assert_eq!(names(&run, path, 6..=6), "6: ui/Form/combine().");
    assert_eq!(names(&run, path, 10..=10), "10: ui/Form/finish().");
    assert!(!names(&run, path, 11..).contains("ui/Form/hidden()."));

    let imported = source.replace("combine =", "import Other as Form\ncombine =");
    let run = resolve(&[
        (path, &imported),
        ("ui/Other.roc", "module [finish]\nfinish = |x| x\n"),
    ]);
    assert!(!names(&run, path, 7..).contains("ui/Form/"));
}

#[test]
fn a_legacy_app_uses_its_imported_siblings_exposed_values() {
    let app = "examples/blog/server.roc";
    let sibling = "examples/blog/Pages.roc";
    let pages = r#"# Generated
interface Pages
    exposes [
        blogPost,
        home,
    ]
    imports []

blogPost = \model -> model
home = "index"
"#;
    let mut files = texts(&[
        (
            app,
            r#"app "server"
    packages { pf: "https://example.org/web.tar.br" }
    imports [
        pf.Task.{ Task },
        pf.Http.{ Request, Response },
        Pages,
    ]
    provides [main] to pf

main = \req ->
    when req is
        Ok post -> Pages.blogPost { post, }
        _ -> Pages.home
"#,
        ),
        (sibling, pages),
        ("docs/examples/blog/Pages.roc", pages),
    ]);
    let first = run(&Roc, &files, None);
    assert_eq!(first.summary.unfinished, 0);
    assert_eq!(
        names(&first, app, 12..),
        "12: examples/blog/Pages/blogPost().\n13: examples/blog/Pages/home."
    );

    // Losing the proof in the sibling must invalidate the unchanged caller,
    // never redirect it to the copy under docs/.
    for changed in [
        pages.replace("blogPost,", ""),
        pages.replace("interface Pages", "interface Other"),
        format!("{pages}blogPost = 0\n"),
    ] {
        files.insert(sibling.to_owned(), changed);
        let next = run(&Roc, &files, Some(&first));
        assert_eq!(next.documents, run(&Roc, &files, None).documents);
        assert_eq!(names(&next, app, 12..=12), "12: ?blogPost");
    }
    files.remove(sibling);
    let next = run(&Roc, &files, Some(&first));
    assert_eq!(names(&next, app, 12..=12), "12: ?blogPost");
}

#[test]
fn legacy_when_arms_keep_local_and_imported_callees_distinct_across_errors() {
    let app = r#"app "sim" packages { pf: "https://example.org/sim" } imports [Queue] provides [main] to pf
main = \entries, choice, ready, { firstEntry, partner, firstIndex, otherIndex } ->
    if ready then
        when choice is
            A -> Queue.setAt entries firstIndex { firstEntry & state: C }
            B -> Queue.setAt entries otherIndex { partner & state: C }
            _ -> entries
    else
        entries
"#;
    let queue = "interface Queue exposes [setAt] imports []\nsetAt = \\xs, i, value -> xs\n";
    let arms = |app: &str, queue: &str| {
        let run = resolve(&[("main.roc", app), ("Queue.roc", queue)]);
        names(&run, "main.roc", 5..=6)
    };
    // The first arm has an error before its body; the second is itself inside an error.
    assert_eq!(
        arms(app, queue),
        "5: ?Queue Queue/setAt(). ?firstEntry ?state ?C\n6: ?B ?Queue Queue/setAt()."
    );
    let open = "5: ?Queue ?setAt ?firstEntry ?state ?C\n6: ?B ?Queue ?setAt";
    assert_eq!(
        arms(&app.replace("[Queue]", "[Queue, pf.Queue]"), queue),
        open
    );
    assert_eq!(arms(app, &queue.replace("[setAt]", "[]")), open);
    assert_eq!(arms(app, &format!("{queue}setAt = 0\n")), open);

    // In the first arm only the head and the group survive in the error.
    // The namesake in the second arm must still go through module lookup.
    let mut local = app.replace(
        "Queue.setAt entries firstIndex { firstEntry & state: C }",
        "setAt entries (List.dropFirst choice 2) partner",
    );
    local.push_str("setAt = \\xs, i, value ->\n    # keep the old entries\n    xs\n");
    assert_eq!(
        arms(&local, queue),
        "5: main/setAt(). ?List ?dropFirst ?partner\n6: ?B ?Queue Queue/setAt()."
    );
    for changed in [
        local.replace("\\entries,", "\\setAt,"),
        local.replace("A ->", "A setAt ->"),
        local.replace("setAt entries (", "setAt as ("),
        local.replace("    xs\n", "other = 0\n"),
        format!("{local}setAt = 0\n"),
    ] {
        assert!(arms(&changed, queue).starts_with("5: ?setAt "), "{changed}");
    }
}

#[test]
fn legacy_when_calls_belong_to_the_swallowed_record_lambda() {
    let path = "Sim.roc";
    let code = r#"interface Sim exposes [apply] imports [Queue]
prior = \xs ->
    if done then
        xs
    else
        otherIndex = 1
        found = Queue.find xs (\item -> item.id == id)
        when found is
            Err Missing -> Err (NotPresent otherIndex)
            Ok item -> Ok { item, otherIndex }

apply = \entries, { firstEntryIdx, firstEntry, otherIndex, partner } ->
    when (firstEntry.state, partner.state) is
        (Healthy, Sick) | (Healthy, Infected) -> Queue.setAt entries firstEntryIdx { firstEntry & state: Infected }
        (Sick, Healthy) | (Infected, Healthy) -> Queue.setAt entries otherIndex { partner & state: Infected }
        _ -> entries

outside = otherIndex
"#;
    let queue = "interface Queue exposes [setAt] imports []\nsetAt = \\xs, i, value -> xs\n";
    let run = resolve(&[(path, code), ("Queue.roc", queue)]);
    let doc = &run.documents[path];
    let position = |o: &frigg_scip::Occurrence| (o.place.start_line + 1, o.place.start_column);
    for (column, expected) in [
        (9, &[(14, 61), (15, 61), (16, 13)][..]),
        (20, &[(14, 69)][..]),
        (35, &[(13, 10), (14, 85)][..]),
        (47, &[(15, 69)][..]),
        (59, &[(13, 28), (15, 82)][..]),
    ] {
        let binding = doc
            .occurrences
            .iter()
            .find(|o| o.is_definition && position(o) == (12, column))
            .expect("a parameter");
        assert!(
            doc.declarations
                .iter()
                .any(|d| d.symbol == binding.symbol && d.kind == frigg_scip::SymbolKind::Parameter)
        );
        let refs: Vec<_> = doc
            .occurrences
            .iter()
            .filter(|o| !o.is_definition && o.symbol == binding.symbol)
            .map(position)
            .collect();
        assert_eq!(refs, expected, "parameter at 12:{column}");
    }
    for line in [14, 15] {
        assert_eq!(
            names(&run, path, line..=line)
                .matches("Queue/setAt().")
                .count(),
            1
        );
    }
    for changed in [
        code.replace("entries otherIndex {", "entries row.otherIndex {"),
        code.replace(
            "(Sick, Healthy) | (Infected, Healthy)",
            "(otherIndex, Healthy)",
        ),
        code.replace("firstEntry, otherIndex,", "firstEntry, entries,"),
    ] {
        let run = resolve(&[(path, &changed), ("Queue.roc", queue)]);
        assert!(!names(&run, path, 15..=15).contains(" 12:47"));
    }
}

#[test]
fn legacy_wildcard_results_and_the_following_values_stay_in_their_own_file() {
    let code = r#"app "route" packages { pf: "https://example.org/pf" } imports [Pages] provides [main] to pf
main = \req ->
    when path req is
        ["rows", key] ->
            hit = List.findFirst rows \row -> row.key == key
            when hit is
                Err _ -> missing
                Ok row -> Pages.detail { row, } |> send
        [""] -> Pages.index { rows, } |> send
        _ -> missing

rows = [
    { title: "one", content: [Text "a"] },
]
missing = Task.ok { status: 404 }
send = \body -> Task.ok body
"#;
    let path = "app/server.roc";
    let copy = "docs/app/server.roc";
    let run = resolve(&[(path, code), (copy, code)]);
    for path in [path, copy] {
        let doc = &run.documents[path];
        let module = path.trim_end_matches(".roc");
        // Both missing identifiers, the shorthand and the two pipes, never the string.
        for (name, suffix, expected) in [
            ("rows", ".", [(5, 34), (9, 31), (12, 1)]),
            ("missing", ".", [(7, 26), (10, 14), (15, 1)]),
            ("send", "().", [(8, 52), (9, 42), (16, 1)]),
        ] {
            let target = format!("frigg roc . . {module}/{name}{suffix}");
            let sites = doc.occurrences.iter().filter_map(|occ| {
                let p = occ.place;
                let line = code.lines().nth(p.start_line as usize)?;
                (line.get(p.start_column as usize..p.end_column as usize)? == name).then(|| {
                    assert_eq!(doc.symbols[occ.symbol as usize], target);
                    assert_eq!(occ.is_definition, p.start_column == 0);
                    (p.start_line + 1, p.start_column + 1)
                })
            });
            assert_eq!(sites.collect::<Vec<_>>(), expected);
        }
    }
    let changed = |source: &str| resolve(&[(path, source), (copy, code)]);
    let same = changed(&code.replace("_ -> missing\n\n", "_ -> rows # missing\n\n"));
    assert_eq!(names(&same, path, 10..=10), "10: app/server/rows.");
    for pattern in [r#"["rows", rows]"#, r#"["x -> y", rows]"#] {
        let shadowed = changed(&code.replace(r#"["rows", key]"#, pattern));
        assert!(!names(&shadowed, path, 4..=5).contains("/rows."));
        assert!(names(&shadowed, path, 9..=9).contains("app/server/rows."));
    }
    for source in [
        code.replace("\\req ->", "\\missing ->"),
        code.replace("\\req ->", "\\req,\n    missing ->"),
        code.replace("    when path", "    missing = 0\n    when path"),
        code.replace(
            "    when path",
            "    (\n        missing, key,\n    ) = req\n    when path",
        ),
        code.replace("missing = Task.ok", "other = Task.ok"),
        format!("{code}missing = 1\n"),
    ] {
        let run = changed(&source);
        let line = source
            .lines()
            .position(|s| s.trim() == "_ -> missing")
            .expect("arm") as u32
            + 1;
        assert_eq!(names(&run, path, line..=line), format!("{line}: ?missing"));
    }
    for source in [
        code.replace("\nrows =", "\n    rows ="),
        code.replace("when path req is", "if path req then"),
        code.replacen(code.lines().next().expect("header"), "module [main]", 1),
        format!("{code}rows = []\n"),
    ] {
        assert!(!names(&changed(&source), path, 4..=10).contains("/rows."));
    }
}

#[test]
fn legacy_pipes_pass_a_spaced_tuple_accessor_to_the_stage() {
    let code = r#"interface Demo exposes [run] imports []
run =
    parse (token "x" |> endWith space)
    |> project .1
project = \parser, fn -> parser
endWith = \p, ending -> p
token = \s -> s
"#;
    let run = resolve(&[("Demo.roc", code)]);
    let head = names(&run, "Demo.roc", 3..=3);
    assert!(
        head.contains("Demo/token().") && head.contains("Demo/endWith()."),
        "{head}"
    );
    let stage = |text: &str| names(&resolve(&[("Demo.roc", text)]), "Demo.roc", 4..=4);
    assert_eq!(stage(code), "4: Demo/project().");
    for changed in [
        code.replace("project .1", "project.1"),
        code.replace("project .1", "Other.project .1"),
        code.replace("run =", "run = \\project ->"),
    ] {
        assert!(!stage(&changed).contains("Demo/project()."), "{changed}");
    }
}

#[test]
fn legacy_split_pipelines_distinguish_a_stage_from_an_argument() {
    let path = "Codec.roc";
    let source = r#"interface Codec exposes [wrap, read] imports []
encode = \item -> item
decode = Decode.custom
wrap = \num ->
    Num.convert num |> encode
read = Decode.custom
    \bytes, @Format {} ->
        Decode.with bytes decode format |> Decode.map convert
"#;
    let refs = |code: &str| names(&resolve(&[(path, code)]), path, 5..);
    // An unrelated unfinished tuple can collapse the entire file into one
    // error, leaving the stage and the passed value as separate siblings.
    let collapsed = format!("{source}unfinished = (a, (b, (c, (d, (e, (f, (g, value\n");
    for source in [source, &collapsed] {
        let found = refs(source);
        assert!(found.contains("Codec/encode()."), "{found}");
        assert!(found.contains("Codec/decode."), "{found}");
        assert!(!refs(&source.replace("\\num ->", "\\encode ->")).contains("Codec/encode()."));
        assert!(!refs(&source.replace("|> encode", "|> Other.encode")).contains("Codec/encode()."));
        let shadowed = refs(&source.replace("\\bytes,", "\\decode,"));
        assert!(!shadowed.contains("Codec/decode."), "{shadowed}");
        assert!(shadowed.contains(" 7:5"), "{shadowed}");
        assert!(
            !refs(&source.replace("bytes decode", "bytes Other.decode")).contains("Codec/decode.")
        );
    }
    let duplicate = collapsed.replace("decode = Decode.custom", "decode = 1\ndecode = 2");
    assert!(!refs(&duplicate).contains("Codec/decode."));
    // Keep the preceding parse error: without it ordinary lookup is available.
    let constant = collapsed.replace("|> encode", "|> decode");
    let run = resolve(&[(path, &constant)]);
    assert!(names(&run, path, 5..=5).ends_with(" ?decode"));
    assert!(names(&run, path, 8..=8).contains("Codec/decode."));
}

#[test]
fn legacy_pipes_keep_dropped_arguments_in_their_own_file() {
    let path = "template/rtl.roc";
    let copy = "docs/template/rtl.roc";
    let code = r#"app "rtl" packages { pf: "https://example.org/pf" } imports [pf.Arg] provides [main] to pf
main =
    when Arg.list! is
        [_, "--help"] | [_, "-h"] -> Stdout.line "help"
        _ ->
            invalid =
                List.map paths \p ->
                    getFileName p
                    |> Str.replaceLast extension "extension" # extension
                |> List.dropIf valid
            if !(List.isEmpty invalid) then
                Stderr.line! "bad"
                Task.err 1
            else
                templates =
                    generate paths
                Stdout.line "ok"

keep = \paths ->
    List.keepIf paths \p ->
        Path.display p
        |> Str.endsWith extension
strip = \path ->
    getFileName path
    |> Str.replaceLast extension ""
extension = ".rtl"
getFileName = \path -> Path.display path
"#;
    // The first `extension` has no identifier node. The other two do.
    let run = resolve(&[(path, code), (copy, code)]);
    for path in [path, copy] {
        let module = path.trim_end_matches(".roc");
        assert_eq!(
            names(&run, path, 8..=8),
            format!("8: {module}/getFileName(). ?p")
        );
        let doc = &run.documents[path];
        let target = format!("frigg roc . . {module}/extension.");
        let sites: Vec<_> = doc
            .occurrences
            .iter()
            .filter(|occ| doc.symbols[occ.symbol as usize].ends_with("extension."))
            .map(|occ| {
                assert_eq!(doc.symbols[occ.symbol as usize], target);
                let p = occ.place;
                (
                    p.start_line + 1,
                    p.start_column,
                    p.end_column,
                    occ.is_definition,
                )
            })
            .collect();
        assert_eq!(
            sites,
            [
                (9, 39, 48, false),
                (22, 24, 33, false),
                (25, 23, 32, false),
                (26, 0, 9, true)
            ]
        );
    }
    for changed in [
        code.replace("_ ->", "getFileName ->"),
        code.replace("invalid =", "getFileName ="),
        code.replace("map paths \\p", "map paths \\getFileName"),
        code.replace("getFileName p\n", "Other.getFileName p\n"),
        code.replace("getFileName p\n", "getFileName p extra\n"),
        code.replace(
            "getFileName = \\path -> Path.display path",
            "getFileName = 0",
        ),
        format!("{code}getFileName = 0\n"),
    ] {
        let run = resolve(&[(path, &changed), (copy, code)]);
        assert!(
            names(&run, path, 8..=8).contains("?getFileName"),
            "{changed}"
        );
    }
    for changed in [
        code.replace("map paths \\p", "map paths \\extension"),
        code.replace("_ ->", "extension ->"),
        code.replace("invalid =", "extension ="),
        code.replace("replaceLast extension", "replaceLast extension!"),
        code.replace("replaceLast extension", "replaceLast extension extra"),
        code.replace("extension = \".rtl\"", ""),
        format!("{code}extension = 1\n"),
    ] {
        let run = resolve(&[(path, &changed), (copy, code)]);
        let line = names(&run, path, 9..=9);
        assert!(
            line.contains("?extension") && !line.contains("/extension"),
            "{line}"
        );
    }
    for decoy in [
        "# |> Str.replaceLast extension",
        "|> Str.replaceLast \"extension\"",
    ] {
        let changed = code.replace("|> Str.replaceLast extension", decoy);
        let run = resolve(&[(path, &changed)]);
        assert!(!names(&run, path, 9..=9).contains("extension"));
    }
    let qualified = code.replace("replaceLast extension", "replaceLast Other.extension");
    let run = resolve(&[(path, &qualified)]);
    assert!(!names(&run, path, 9..=9).contains("/extension"));
    assert!(!Roc.can_guess(&Guess {
        symbol: "frigg roc . . template/rtl/extension.",
        name: "extension",
        before: "    |> Str.replaceLast ",
        written: "extension",
        after: " \"\"",
    }));
}

#[test]
fn legacy_bang_calls_keep_the_written_span_and_the_same_file_definition() {
    let path = "app/main.roc";
    let app = r#"app "demo" packages { pf: "https://example.org/package" }
    imports [pf.Task.{ Task }, pf.Stderr, pf.File]
    provides [main] to pf
taskAll : List a, (a -> Task b err) -> Task (List b) err
taskAll = \items, task -> Task.ok items
line = \s -> Task.ok s
writeUtf8 = \s -> Task.ok s

main =
    when Arg.list! is
        [_, "--help"] | [_, "-h"] ->
            Stderr.line! "start"
            Stderr.line! "next"
            templates =
                taskAll! paths \path ->
                    File.readUtf8 path
                    |> Task.onErr \err ->
                        Stderr.line! "oops"
                        Task.err 1
            File.writeUtf8! "out" templates
        _ -> Task.err 1
"#;
    let run = resolve(&[(path, app), ("docs/app/main.roc", app)]);
    let document = &run.documents[path];
    let sites: Vec<_> = document
        .occurrences
        .iter()
        .filter(|occurrence| document.symbols[occurrence.symbol as usize].ends_with("/taskAll()."))
        .map(|occurrence| {
            let place = occurrence.place;
            (
                place.start_line + 1,
                place.start_column,
                place.end_column,
                occurrence.is_definition,
            )
        })
        .collect();
    assert_eq!(
        sites,
        [(4, 0, 7, false), (5, 0, 7, true), (15, 16, 24, false)]
    );
    assert_eq!(names(&run, path, 15..=15), "15: app/main/taskAll().");
    assert!(!names(&run, path, 12..).contains("/line()."));
    assert!(!names(&run, path, 12..).contains("/writeUtf8()."));
    assert!(!Roc.can_guess(&Guess {
        symbol: "frigg roc . . Other/`line!`().",
        name: "line!",
        before: "Stderr.",
        written: "line!",
        after: " \"oops\"",
    }));
}

#[test]
fn legacy_bang_requires_an_unambiguous_application_and_not_a_literal_name() {
    let app = r#"interface Work exposes [run] imports []
run = work! input
pipe = input |> work!
held = work!
passed = pass work! input
qualified = Other.work! input
shadowed = \work -> work! input
unrelated = data! input
notATask = plain! input
missing = declared! input
data = 1
plain : Str -> Str
plain = \s -> s
declared : Str -> Task Str err
work = \input -> Task.ok input
"#;
    let path = "Work.roc";
    let run = resolve(&[(path, app)]);
    assert_eq!(names(&run, path, 2..=3), "2: Work/work().\n3: Work/work().");
    assert!(!names(&run, path, 4..=10).contains("Work/"));
    for extra in ["work = \\x -> Task.ok x", "work! = |x| x"] {
        let other = format!("{app}{extra}\n");
        let run = resolve(&[(path, &other)]);
        assert!(!names(&run, path, 2..=3).contains("Work/work()."));
    }
    let modern = "module [run]\nwork = |x| x\nwork! = |x| x\nrun = work!(1)\nheld = work!\n";
    let run = resolve(&[(path, modern)]);
    assert_eq!(names(&run, path, 4..), "4: Work/work!().\n5: Work/work!().");
}

#[test]
fn legacy_imports_distinguish_packages_conflicts_and_missing_imports() {
    for (imports, expected) in [
        ("pf.Pages", ""),
        ("pf.Http.{ Request, Pages, Response }", ""),
        ("pf.Http.{ Pages }, Pages", "5: ?render"),
        ("Pages, pf.Pages", "5: ?render"),
        ("pf.Pages, Pages", "5: ?render"),
        ("# Pages", "5: ?render"),
        ("", "5: ?render"),
        ("Pages", "5: Pages/render."),
    ] {
        let app = format!(
            r#"app "demo" packages {{ pf: "https://example.org/package" }}
    imports [{imports}
    ]
    provides [main] to pf
main = Pages.render
"#
        );
        let run = resolve(&[
            ("main.roc", &app),
            (
                "Pages.roc",
                "interface Pages exposes [render] imports []\nrender = 1\n",
            ),
        ]);
        assert_eq!(names(&run, "main.roc", 5..), expected, "{imports}");
    }
}

#[test]
fn package_and_module_exports_link_each_step_of_a_forwarded_value() {
    let app = "examples/batch.roc";
    let wrapper = "src/Pg/Batch.roc";
    let mut files = texts(&[
        (
            app,
            "app [main!] { pg: \"../src/main.roc\" }\nimport pg.Pg.Batch\nmain! = |_| [] |> Pg.Batch.sequence\n",
        ),
        ("src/main.roc", "package [Pg.Batch] {}\n"),
        (
            wrapper,
            "module [Batch, sequence]\nimport Batch\nBatch a : Batch.Batch a\nsequence : _ -> Batch _\nsequence = Batch.sequence\n",
        ),
        (
            "src/Batch.roc",
            "module [Batch, sequence]\nBatch a := [Batch a]\nsequence = |items| items\n",
        ),
        ("other/Batch.roc", "module [sequence]\nsequence = |x| x\n"),
    ]);
    let first = run(&Roc, &files, None);
    assert_eq!(first.summary.unfinished, 0);
    assert!(names(&first, app, 3..=3).ends_with("src/Pg/Batch/sequence()."));
    assert!(names(&first, wrapper, 5..=5).ends_with("src/Batch/sequence()."));

    // The references themselves are unchanged. Each exported name is a dependency.
    for (file, from, to, caller, line) in [
        ("src/main.roc", "Pg.Batch", "Pg.Other", app, 3),
        (wrapper, "Batch, sequence", "Batch", app, 3),
        ("src/Batch.roc", "Batch, sequence", "Batch", wrapper, 5),
    ] {
        let old = files[file].clone();
        files.insert(file.to_owned(), old.replace(from, to));
        let next = run(&Roc, &files, Some(&first));
        assert_eq!(next.documents, run(&Roc, &files, None).documents);
        assert!(!names(&next, caller, line..=line).contains("/sequence()."));
        files.insert(file.to_owned(), old);
    }
}

#[test]
fn conflicting_shorthands_do_not_pick_a_module_by_import_order() {
    let run = resolve(&[
        (
            "main.roc",
            "app [main!] { a: \"a/main.roc\", b: \"b/main.roc\" }\nimport a.Net.Wire\nimport b.Net.Wire\nmain! = |_| Net.Wire.send\n",
        ),
        ("a/main.roc", "package [Net.Wire] {}\n"),
        ("b/main.roc", "package [Net.Wire] {}\n"),
        ("a/Net/Wire.roc", "module [send]\nsend = |it| it\n"),
        ("b/Net/Wire.roc", "module [send]\nsend = |it| it\n"),
    ]);
    assert!(!names(&run, "main.roc", 4..).contains("/send()."));
}

#[test]
fn indented_lambdas_resolve_helpers_in_bindings_and_nested_interpolation() {
    let run = resolve(&[(
        "Cmd.roc",
        r#"module [inspect]
inspect = |cmd|
    { kind, bindings } = cmd
    kind_str = inspect_kind(kind)
    more = bindings
        |> List.map(|val|
            n = val
            "${inspect_binding(n)}",
        )
    "${kind_str}${more}"
inspect_kind = |kind| kind
inspect_binding = |val| val
"#,
    )]);
    assert_eq!(names(&run, "Cmd.roc", 4..=4), "4: Cmd/inspect_kind(). 3:6");
    assert_eq!(
        names(&run, "Cmd.roc", 8..=8),
        "8: Cmd/inspect_binding(). 7:12"
    );
    assert_eq!(names(&run, "Cmd.roc", 10..=10), "10: 4:4 5:4");
}

#[test]
fn split_legacy_parameters_reach_only_unshadowed_string_interpolations() {
    let path = "Show.roc";
    let code = r#"interface Show exposes [log, point, decode] imports []
log = \msg, val ->
    Stdout.line "$(msg): $(Inspect.toStr val) $(unknown) \$(msg)"
handle = \err ->
    Stdout.line "error: $(Inspect.toStr err)"
point = \{ x, y, z } ->
    "$(Num.toStr x),$(Num.toStr y),$(Num.toStr z)"
decode = \bytes ->
    when Str.fromUtf8 bytes is
        Ok s -> s
        Err _ ->
            crash "input: $(Inspect.toStr bytes)"
outside = "$(msg)"
msg = "global"
append = \msg, val ->
    path = Path.fromStr "out"
    Task.await Clock.now \now ->
        stamp = Clock.toStr now
        send path "$(msg) $(Inspect.toStr val)"
"#;
    let sugar = code
        .replace(
            "Task.await Clock.now \\now ->",
            "now <- Clock.now |> Task.await",
        )
        .replace("        stamp", "    stamp")
        .replace("        send", "    send")
        .replace('\n', "\r\n");
    let run = resolve(&[(path, code), ("docs/Show.roc", &sugar)]);
    for path in [path, "docs/Show.roc"] {
        assert_eq!(
            names(&run, path, 2..=7),
            "3: 2:7 2:12\n5: 4:10\n7: 6:11 6:14 6:17"
        );
        assert!(names(&run, path, 9..=9).contains(" 8:10"));
        assert_eq!(names(&run, path, 12..=12), "12: 8:10");
        assert_eq!(names(&run, path, 19..), "19: 15:10 15:15");
    }
    assert_eq!(names(&run, path, 13..=13), "13: Show/msg.");
    for changed in [
        code.replace("Err _ ->", "Err bytes ->"),
        code.replace("crash", "bytes = other\n            crash"),
        code.replace("crash", "map \\bytes ->\n                crash"),
        code.replace("toStr bytes", "toStr Other.bytes"),
    ] {
        let run = resolve(&[(path, &changed)]);
        assert!(!names(&run, path, 12..=13).contains(" 8:10"));
    }
    let duplicate = code.replace("\\msg, val", "\\msg, msg");
    let run = resolve(&[(path, &duplicate)]);
    assert_eq!(names(&run, path, 3..=3), "3: ?msg");
}

#[test]
fn legacy_nested_lambdas_keep_their_parameter_and_record_uses_separate() {
    let path = "Demo.roc";
    let code = r#"interface Demo exposes [one, two] imports []
one = \name, run, @Input { dependsOn }, next ->
    helper = \bytes ->
        when Decode.read bytes Codec.default is
            Ok arg -> arg
    step = { run: helper }
    step
two = \name, run, @Input a, @Input b, next ->
    helper = \bytes ->
        { result, rest } = Decode.read bytes Codec.default
        result
    step = { run: helper }
    step
outside = (helper, bytes)
helper = 0
bytes = 0
"#;
    let run = resolve(&[(path, code)]);
    assert_eq!(names(&run, path, 3..=6), "4: 3:14\n6: 3:4");
    assert_eq!(names(&run, path, 9..=12), "10: 9:14\n12: 9:4");
    assert_eq!(names(&run, path, 14..), "14: Demo/helper. Demo/bytes.");

    for changed in [
        code.replace("    step =", "  step ="),
        code.replace("        result\n", "    helper = other\n"),
        code.replace("run: helper", "run: value.helper"),
        code.replace("run: helper", "run: \"helper\""),
    ] {
        let run = resolve(&[(path, &changed)]);
        let refs = names(&run, path, 12..=12);
        assert!(!refs.contains(" 3:4") && !refs.contains(" 9:4"));
    }
}

#[test]
fn split_legacy_parameters_stay_with_the_outer_declaration_across_a_local_helper() {
    let path = "Range.roc";
    let source = r#"interface Range exposes [draw] imports []
reject = \value, limit, high ->
    rest = value % limit
    value - rest > high - limit
draw = \state, next, limit ->
    retry : state -> (state, U32)
    retry = \s ->
        (t, n) = next s
        if reject n limit Num.maxU32 then
            retry t
        else
            (t, n % limit)
    when limit is
        0 -> (state, 0)
        _ -> retry state
expect
    limit = 2
    limit == 2
"#;
    let sites = |input: &str| {
        let run = resolve(&[(path, input)]);
        let doc = &run.documents[path];
        doc.declarations
            .iter()
            .filter(|d| d.name == "limit" && d.kind == frigg_scip::SymbolKind::Parameter)
            .map(|d| {
                doc.occurrences
                    .iter()
                    .filter(|o| o.symbol == d.symbol)
                    .map(|o| o.place.start_line + 1)
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(sites(source), [vec![2, 3, 4], vec![5, 9, 12, 13]]);
    for shadow in [
        source.replace("retry = \\s", "retry = \\limit"),
        source.replace("(t, n) =", "(t, limit) ="),
        source.replace("next, limit", "limit, limit"),
        source.replace("n limit Num", "n Other.limit Num"),
    ] {
        assert!(
            !sites(&shadow)
                .iter()
                .any(|s| s.contains(&5) && s.contains(&9))
        );
    }
}

#[test]
fn a_piped_callback_keeps_its_inline_argument_in_the_group() {
    let source = r#"interface Case exposes [run] imports []
run = \items, keys ->
    items
    |> List.findFirst \key -> check keys (List.dropFirst items key)
    |> Result.isOk
other = key
key = 0
"#;
    let run = resolve(&[("Case.roc", source)]);
    assert!(names(&run, "Case.roc", 4..=4).contains(" 4:23"));
    assert_eq!(names(&run, "Case.roc", 6..=6), "6: Case/key.");
    for expr in ["obj.key", "\"key\"", "\\key -> key"] {
        let changed = source.replace("items key)", &format!("items {expr})"));
        let run = resolve(&[("Case.roc", &changed)]);
        assert!(!names(&run, "Case.roc", 4..=4).contains(" 4:23"), "{expr}");
    }
}

#[test]
fn a_legacy_callback_parameter_is_not_redeclared_by_dbg() {
    let code = r#"interface Wire exposes [read] imports []
first = \x ->
        { value, rest } = Stream.run x reader
        when value is
            Ok item -> apply rest item
            Err e -> { result: Err e, rest: rest }
read : a, (a, U64 -> [Next (Parser a), End]), (a -> Result b Failure) -> Parser b
read = \seed, step, finish -> Stream.wrap \input, @Wire {} ->
        dbg input
        walk = \bytes, state, i ->
            when step state i is
                Next reader ->
                    { value: parsed, rest: more } = Stream.run bytes reader
                    walk more parsed (i + 1)
                End -> { value: state, rest: bytes }
        { value, rest } = walk input seed 0
        finish value
"#;
    let path = "Wire.roc";
    let run = resolve(&[(path, code)]);
    let doc = &run.documents[path];
    let param = doc
        .declarations
        .iter()
        .find(|d| d.name == "input")
        .expect("callback argument");
    assert_eq!(param.kind, frigg_scip::SymbolKind::Parameter);
    let sites: Vec<_> = doc
        .occurrences
        .iter()
        .filter(|o| o.symbol == param.symbol)
        .map(|o| {
            (
                o.place.start_line + 1,
                o.place.start_column + 1,
                o.is_definition,
            )
        })
        .collect();
    assert_eq!(sites, [(8, 44, true), (9, 13, false), (16, 32, false)]);
    for name in ["parsed", "more"] {
        let declaration = doc
            .declarations
            .iter()
            .find(|d| d.name == name)
            .expect("record binding");
        assert!(doc.symbols[declaration.symbol as usize].starts_with("local "));
    }
    for changed in [
        code.replace("dbg input", "dbg input\n        input = other"),
        code.replace("walk input seed", "walk other.input seed"),
        code.replace("walk input seed", "record.walk input seed"),
        code.replace("walk input seed", "walk \"input\" seed"),
    ] {
        let run = resolve(&[(path, &changed)]);
        assert!(!names(&run, path, 16..).contains(" 8:43"), "{changed}");
    }
}

#[test]
fn split_legacy_helpers_keep_the_recursive_and_enclosing_calls_local() {
    let code = r#"interface Steps exposes [collect] imports []
collect = \seed, next, limit ->
    walk = \value, acc ->
        if (List.len acc) >= limit then
            (value, acc)
        else
            (more, item) = next value
            walk more (List.append acc item)
    walk seed []
again = \first, last ->
    walk = \current ->
        walk current
    walk first
outside = walk
walk = 0
"#;
    let path = "Steps.roc";
    let copy = "docs/Steps.roc";
    let run = resolve(&[(path, code), (copy, code)]);
    for file in [path, copy] {
        let doc = &run.documents[file];
        for (line, calls) in [(3, [(8, 12), (9, 4)]), (11, [(12, 8), (13, 4)])] {
            let binding = doc
                .occurrences
                .iter()
                .find(|o| {
                    o.is_definition && o.place.start_line + 1 == line && o.place.start_column == 4
                })
                .expect("local function");
            assert!(doc.symbols[binding.symbol as usize].starts_with("local "));
            assert!(doc.declarations.iter().any(|d| d.symbol == binding.symbol
                && d.name == "walk"
                && d.kind == frigg_scip::SymbolKind::Function));
            let refs: Vec<_> = doc
                .occurrences
                .iter()
                .filter(|o| !o.is_definition && o.symbol == binding.symbol)
                .map(|o| (o.place.start_line + 1, o.place.start_column))
                .collect();
            assert_eq!(refs, calls);
        }
        assert!(names(&run, file, 14..=14).ends_with("Steps/walk."));
    }

    let shadow = code.replace("(more, item)", "(walk, item)");
    let run = resolve(&[(path, &shadow)]);
    assert!(names(&run, path, 8..=8).contains(" ?walk"));
    assert!(names(&run, path, 9..=9).contains(" 3:4"));
    for changed in [
        code.replace("walk more", "Other.walk more"),
        code.replace("walk more", "# walk more"),
        code.replace("walk more (List.append acc item)", r#""walk more""#),
        code.replace("(more, item) = next value", "walk = next value"),
        code.replace("            (more, item) = next value", "  other = 1"),
        code.replace("walk more", "walk as alias"),
    ] {
        let run = resolve(&[(path, &changed)]);
        assert!(!names(&run, path, 8..=8).contains(" 3:4"), "{changed}");
    }
    for changed in [
        code.replace("    walk seed", "  walk seed"),
        code.replace("    walk seed", "      walk seed"),
        code.replace("    walk seed", "    walk = other\n    walk seed"),
        code.replace("    walk seed", "    other = walk\n        walk seed"),
    ] {
        let run = resolve(&[(path, &changed)]);
        assert!(!names(&run, path, 9..).contains(" 3:4"), "{changed}");
    }
}

fn split_helper_calls(source: &str) -> Vec<std::ops::Range<usize>> {
    let tree = frigg_syntax::Parser::new(frigg_grammar_roc::LANGUAGE.into())
        .parse(source)
        .expect("Roc tree");
    let retry = frigg_scip_roc::recover_legacy_tree(&tree, source);
    let root = retry.as_ref().unwrap_or(&tree).root_node();
    frigg_scip_roc::legacy_local_calls(root, source).collect()
}

#[test]
fn split_legacy_helpers_in_tag_arms_and_returned_lambdas_stay_distinct() {
    let mut code = String::from(
        r#"interface Steps exposes [repeat] imports []
repeat = \step ->
    walk = \item, values ->
        when step item is
            Stop -> values
            More m -> walk m.rest (List.append values m.val)

    \input -> walk input []
again = \step, done ->
    walk = \item, values ->
        when done item is
            Stop -> values
            More _ ->
                when step item is
                    Break -> values
                    More m -> walk m.rest (List.append values m.val)

    \input -> walk input []
outside = walk
walk = 0
"#,
    );
    // Force a whole-file backpass retry. A proven site must not also be open.
    for i in 0..5 {
        let _ = writeln!(
            code,
            "read{i} =\n    (buf, _) <- take byte (stop \"}}\")\n        |> map\n    buf"
        );
    }
    let path = "Steps.roc";
    let run = resolve(&[(path, &code)]);
    let doc = &run.documents[path];
    let mut previous = None;
    for (line, calls) in [(3, [(6, 22), (8, 14)]), (10, [(16, 30), (18, 14)])] {
        let mut symbol = None;
        for (row, col) in [(line, 4), calls[0], calls[1]] {
            let mut at = doc
                .occurrences
                .iter()
                .filter(|o| o.place.start_line + 1 == row && o.place.start_column == col);
            let occurrence = at.next().expect("helper site");
            assert!(at.next().is_none());
            assert_eq!(occurrence.is_definition, row == line);
            assert!(doc.symbols[occurrence.symbol as usize].starts_with("local "));
            assert_eq!(*symbol.get_or_insert(occurrence.symbol), occurrence.symbol);
        }
        assert_ne!(symbol, previous);
        previous = symbol;
    }
    assert!(names(&run, path, 19..=19).ends_with("Steps/walk."));
    let expected: Vec<_> = code
        .match_indices("walk ")
        .filter(|(i, _)| !code[*i..].starts_with("walk ="))
        .map(|(i, _)| i..i + 4)
        .collect();
    assert_eq!(split_helper_calls(&code), expected);

    for (from, to, line) in [
        ("More m ->", "More walk ->", 6),
        ("More m ->", "More (walk, m) ->", 6),
        ("\\input ->", "\\walk ->", 8),
    ] {
        let changed = code.replacen(from, to, 1);
        let run = resolve(&[(path, &changed)]);
        let refs = names(&run, path, line..=line);
        assert!(refs.contains(" ?walk") && !refs.contains(" 3:4"), "{refs}");
        assert_eq!(split_helper_calls(&changed).len(), 3);
    }
}

#[test]
fn split_legacy_helper_after_a_guard_and_an_erroneous_tuple_requires_an_aligned_application() {
    let code = r#"interface Steps exposes [take] imports []
take = \seed, keep ->
    walk = \cur, items ->
        when pull cur is
            More (item, rest) if keep item ->
                walk rest (List.append items item)
            More _ | Done ->
                (
                    Value.decode (Bytes.read items) "",
                    cur,
                )
    walk seed []
"#;
    let path = "Steps.roc";
    let run = resolve(&[(path, code)]);
    assert!(names(&run, path, 5..=5).contains(" 5:18"));
    for line in [6, 12] {
        assert!(names(&run, path, line..=line).contains(" 3:4"));
    }
    let inner = code.find("walk rest").expect("guarded call");
    let outer = code.find("walk seed").expect("aligned call");
    let (inner, outer) = (inner..inner + 4, outer..outer + 4);
    assert_eq!(split_helper_calls(code), [inner.clone(), outer.clone()]);
    let shadow = code.replace("(item, rest)", "(walk, rest)");
    assert_eq!(split_helper_calls(&shadow), [outer]);
    for result in [
        "  walk seed []",
        "    other = 0\n    walk seed []",
        "    Other.walk seed []",
        "    # walk seed []",
        "    \"walk seed []\"",
        "    walk seed as alias []",
    ] {
        let changed = code.replace("    walk seed []", result);
        let run = resolve(&[(path, &changed)]);
        assert!(!names(&run, path, 12..).contains(" 3:4"), "{changed}");
        assert_eq!(
            split_helper_calls(&changed),
            std::slice::from_ref(&inner),
            "{changed}"
        );
    }
}

#[test]
fn split_legacy_helper_spans_require_two_plain_unambiguous_heads() {
    let code = r#"interface Steps exposes [start] imports []
start = \seed, limit ->
    run = \item, acc ->
        run item acc
    run seed []
run = 0
"#;
    let spans = |source: &str| {
        let tree = frigg_syntax::Parser::new(frigg_grammar_roc::LANGUAGE.into())
            .parse(source)
            .expect("Roc tree");
        frigg_scip_roc::legacy_local_lambdas(tree.root_node(), source)
            .map(|n| (n.start_byte(), n.end_byte()))
            .collect::<Vec<_>>()
    };
    let start = code.find("run =").expect("helper name");
    assert_eq!(spans(code), [(start, start + 3)]);
    let single = code.replace("seed, limit", "seed");
    let start = single.find("run =").expect("helper in outer body");
    assert_eq!(spans(&single), [(start, start + 3)]);
    for changed in [
        code.replace("seed, limit", "seed, run"),
        code.replace("item, acc", "run, acc"),
        code.replace("item, acc", "item, item"),
        code.replace("item, acc", "{ item }, acc"),
    ] {
        assert!(spans(&changed).is_empty());
        assert!(split_helper_calls(&changed).is_empty());
        let run = resolve(&[("Steps.roc", &changed)]);
        let refs = names(&run, "Steps.roc", 4..=5);
        assert!(
            refs.contains("4: ?run") && refs.contains("5: ?run"),
            "{changed}: {refs}"
        );
    }
    for changed in [
        code.replace("    run =", "    # run ="),
        code.replace("    run =", "    \"run ="),
        code.replace("item, acc", "(item, acc)"),
        code.replace("        run item", "    run item"),
    ] {
        assert!(spans(&changed).is_empty(), "{changed}");
    }
}

#[test]
fn record_updates_and_nested_strings_preserve_module_calls() {
    let path = "Steps.roc";
    let code = r#"module [start]
start = |state, data|
    Ok({ state & value: render(data) })

render = |data| "[$(join(data, ""))]"
join = |data, sep| Str.join_with(data, sep)
"#;
    let run = resolve(&[(path, code)]);
    assert_eq!(names(&run, path, 3..=3), "3: 2:9 Steps/render(). 2:16");
    assert_eq!(names(&run, path, 5..=5), "5: Steps/join(). 5:10");
}

#[test]
fn interpolated_calls_resolve_functions_with_open_record_parameters() {
    let path = "Label.roc";
    let code = r#"module [describe]
label : { name : Str }* -> Str
label = |item| item.name
describe = |input| "Missing $(label(input))"
"#;
    let run = resolve(&[(path, code)]);
    assert_eq!(names(&run, path, 4..), "4: Label/label(). 4:12");
}

#[test]
fn a_record_row_variable_keeps_the_exported_signature_with_its_body() {
    let api = "module [make]\nmake : Str -> Builder Str {}row Next\nmake = |s| s\n";
    let client = "import Api\nimport Other\nrun = Api.make(\"hi\")\n";
    let run = resolve(&[
        ("Api.roc", api),
        ("Other.roc", "module [make]\nmake = |s| s\n"),
        ("Client.roc", client),
    ]);
    assert_eq!(names(&run, "Client.roc", 3..), "3: Api/make().");
    assert_eq!(
        names(&run, "Api.roc", 1..=2),
        "1: Api/make().\n2: Api/make()."
    );
}

#[test]
fn a_piped_projection_reads_the_field_and_passes_its_type_to_the_next_stage() {
    let path = "Label.roc";
    let code = r#"module [describe]
Item : { name : Str }
Row : { item : Item }
name = |x| x
describe : Row -> Str
describe = |row| "$(row |> .item |> .name |> name)"
"#;
    let run = resolve(&[(path, code)]);
    assert_eq!(
        names(&run, path, 6..),
        "6: 6:12 Label/Row#item. Label/Item#name. Label/name()."
    );
}

#[test]
fn a_legacy_record_update_cannot_swallow_the_following_functions() {
    let code = r#"app "sim" packages { pf: "https://example.org/sim" } imports [] provides [main] to pf
main = \w, p ->
    x = 0
    { w &
        one: x,
        two: p,
    }
other = \a, b ->
    count = 1
    count
arrive = \w, p ->
    { time, waits } = w
    when attempt w p is
        Ok v -> v
attempt = \w, p ->
    if w.ready > 0 then
        Ok (serve w p)
    else
        Err Full
serve = \w, p ->
    { time, events } = w
    w
again = \w, p ->
    when Queue.first p is
        Ok (rest, next) ->
            serve { w & waits: rest } next
        Err Empty -> w
"#;
    let path = "sim/main.roc";
    let copy = "docs/sim/main.roc";
    let run = resolve(&[(path, code), (copy, code)]);
    for path in [path, copy] {
        let doc = &run.documents[path];
        let module = path.trim_end_matches(".roc");
        for (name, sites) in [
            ("attempt", &[(13, 9, false), (15, 0, true)][..]),
            (
                "serve",
                &[(17, 12, false), (20, 0, true), (26, 12, false)][..],
            ),
        ] {
            let found: Vec<_> = doc
                .occurrences
                .iter()
                .filter_map(|occ| {
                    let place = occ.place;
                    let line = code.lines().nth(place.start_line as usize)?;
                    (line.get(place.start_column as usize..place.end_column as usize)? == name)
                        .then(|| {
                            assert_eq!(
                                doc.symbols[occ.symbol as usize],
                                format!("frigg roc . . {module}/{name}().")
                            );
                            (place.start_line + 1, place.start_column, occ.is_definition)
                        })
                })
                .collect();
            assert_eq!(found, sites);
        }
    }
    for changed in [
        code.replace("attempt = \\w", "attempt = \\serve"),
        code.replace("Ok (serve", "Ok (Other.serve"),
        format!("{code}serve = \\a, b -> a\n"),
        format!("{code}serve = 1\n"),
    ] {
        let run = resolve(&[(path, &changed), (copy, code)]);
        assert!(!names(&run, path, 17..=17).contains("/serve"));
    }
    let shadowed = code
        .replace("arrive = \\w, p", "arrive = \\w, attempt")
        .replace("again = \\w, p", "again = \\w, serve");
    let run = resolve(&[(path, &shadowed)]);
    assert!(!names(&run, path, 11..=13).contains("/attempt"));
    assert!(!names(&run, path, 23..=26).contains("/serve"));
}

#[test]
fn a_split_legacy_function_annotation_links_to_the_body() {
    let code = r#"interface Ci exposes [step, setup] imports [Job]
step : Str,
    (a -> Task b Str),
    (Input b -> Job)
    -> Job where a implements Decoding, b implements Encoding
step = \name, run, next ->
    next name
    |> Job.addStep run
setup : a -> Job where a implements Encoding
other = 42
"#;
    let job = "interface Job exposes [addStep] imports []\naddStep = \\step -> step\n";
    let run = resolve(&[("Ci.roc", code), ("Job.roc", job)]);
    let doc = &run.documents["Ci.roc"];
    let sites: Vec<_> = doc
        .occurrences
        .iter()
        .filter(|occ| occ.place.start_column == 0 && occ.place.start_line > 0)
        .map(|occ| {
            let symbol = doc.symbols[occ.symbol as usize].as_str();
            (occ.place.start_line + 1, occ.is_definition, symbol)
        })
        .collect();
    assert_eq!(
        sites,
        [
            (2, false, "frigg roc . . Ci/step()."),
            (6, true, "frigg roc . . Ci/step()."),
            (9, true, "frigg roc . . Ci/setup()."),
            (10, true, "frigg roc . . Ci/other."),
        ]
    );
    assert!(names(&run, "Ci.roc", 8..=8).contains("Job/addStep()."));
}

#[test]
fn a_legacy_pattern_error_can_swallow_an_annotated_file_lambda() {
    let code = r#"interface Demo exposes [render] imports []
render = \rows ->
    result = rows |> indent |> indent
    indent result
merge = \state, elem ->
    when inspect state elem is
        ([.. as rest, Text x], Text y) ->
            combined = Str.concat x y |> Text
            rest |> List.append combined
        _ -> List.append state elem

indent : Str -> Str
indent = \input ->
    Str.trim input
"#;
    let path = "example/Demo.roc";
    let copy = "docs/example/Demo.roc";
    let run = resolve(&[(path, code), (copy, code)]);
    for path in [path, copy] {
        let doc = &run.documents[path];
        let symbol = format!("frigg roc . . {}/indent().", path.trim_end_matches(".roc"));
        let sites: Vec<_> = doc
            .occurrences
            .iter()
            .filter(|occ| doc.symbols[occ.symbol as usize] == symbol)
            .map(|occ| {
                let place = occ.place;
                assert_eq!(place.end_column - place.start_column, 6);
                (place.start_line + 1, place.start_column, occ.is_definition)
            })
            .collect();
        assert_eq!(
            sites,
            [
                (3, 21, false),
                (3, 31, false),
                (4, 4, false),
                (12, 0, false),
                (13, 0, true)
            ]
        );
        assert!(
            !doc.symbols
                .iter()
                .any(|symbol| symbol.contains("/combined"))
        );
    }

    let (prefix, tail) = code.split_once("indent :").expect("indent signature");
    for changed in [
        code.replace(
            "interface Demo exposes [render] imports []",
            "module [render]",
        ),
        code.replace("indent :", "other :"),
        code.replace("indent =", "    indent ="),
        code.replace("\\input ->", "\\input, input ->"),
        code.replace("    Str.trim input", "    # no body"),
        format!("{prefix}    \"\"\"\nindent :{tail}    \"\"\"\n"),
        format!("{prefix}    {{\nindent :{tail}    }}\n"),
        format!("{prefix}# indent : Str -> Str\n# indent = \\s -> s\n"),
    ] {
        let run = resolve(&[(path, &changed), (copy, code)]);
        assert!(
            !run.documents[path]
                .symbols
                .iter()
                .any(|s| s.contains("/indent")),
            "{changed}"
        );
    }
    for changed in [
        code.replace("\\rows ->", "\\indent ->"),
        code.replace("    result =", "    indent = \\s -> s\n    result ="),
        code.replace(
            "    result =",
            "    (\n        indent,\n        other\n    ) = rows\n    result =",
        ),
        code.replacen("indent", "Other.indent", 3),
        format!("{code}indent = 0\n"),
    ] {
        let run = resolve(&[(path, &changed), (copy, code)]);
        assert!(!names(&run, path, 2..=8).contains("/indent"), "{changed}");
    }
}

#[test]
fn legacy_tuple_backpasses_keep_later_definitions_and_their_arguments_in_each_copy() {
    let path = "example/Parser.roc";
    let copy = "docs/example/Parser.roc";
    let mut code = String::from(
        r#"interface Parser exposes [read0] imports []
buf = 0
# (buf, _) <- take byte
sample = """
    (buf, _) <- take byte
fake = byte
    """
"#,
    );
    // Repeated wildcard tuples can leave the entire module under one ERROR.
    for i in 0..5 {
        let _ = writeln!(
            code,
            "read{i} =\n    (buf, _) <- take byte (stop \"}}\")\n        |> map\n    buf"
        );
    }
    code.push_str(
        r#"text =
    byte
    |> map
byte : Parser U8
byte = \input -> input
"#,
    );
    let run = resolve(&[(path, &code), (copy, &code)]);
    for path in [path, copy] {
        let doc = &run.documents[path];
        let module = path.trim_end_matches(".roc");
        let symbol = format!("frigg roc . . {module}/byte().");
        let sites: Vec<_> = doc
            .occurrences
            .iter()
            .filter(|occ| doc.symbols[occ.symbol as usize] == symbol)
            .map(|occ| {
                (
                    occ.place.start_line + 1,
                    occ.place.start_column,
                    occ.is_definition,
                )
            })
            .collect();
        assert_eq!(
            sites,
            [
                (9, 21, false),
                (13, 21, false),
                (17, 21, false),
                (21, 21, false),
                (25, 21, false),
                (29, 4, false),
                (31, 0, false),
                (32, 0, true)
            ]
        );
        assert!(!doc.symbols.iter().any(|name| name.contains("/fake")));
        assert!(!names(&run, path, 8..=27).contains("/buf."));
    }
    let duplicate = code.replace("buf = 0", "byte = 0");
    let run = resolve(&[(path, &duplicate), (copy, &code)]);
    assert!(!names(&run, path, 8..=29).contains("/byte"));
}

#[test]
fn legacy_backpasses_preserve_a_proven_sibling_export() {
    let app = "template/rtl.roc";
    let sibling = "template/Parser.roc";
    let caller = r#"app "rtl" packages { pf: "https://example.org/pf" } imports [Parser, CodeGen] provides [main] to pf
main = compile templates
compile = \templates ->
    templates
    |> List.map \{ path, template } ->
        name =
            getFileName path
            |> Str.replaceLast extension ""
        { name, nodes: Parser.parse template }
    |> CodeGen.generate
getFileName = \path -> Path.display path
"#;
    let mut parser = String::from(
        r#"interface Parser exposes [parse] imports []
parse : Str -> Str
parse = \input -> input
Parser a : Str -> a
"#,
    );
    // The wildcard backpasses collapse the whole sibling, including its intact prefix.
    for i in 0..5 {
        let _ = writeln!(
            parser,
            "read{i} =\n    (buf, _) <- take byte (stop \"}}\")\n        |> map\n    buf"
        );
    }
    parser.push_str("expect\n    result = parse \"foo\"\n    result == \"foo\"\n");
    let mut files = texts(&[
        (app, caller),
        (sibling, &parser),
        ("docs/template/Parser.roc", &parser),
        (
            "template/CodeGen.roc",
            "interface CodeGen exposes [generate] imports []\ngenerate = \\xs -> xs\n",
        ),
    ]);
    let first = run(&Roc, &files, None);
    assert_eq!(first.summary.unfinished, 0);
    assert_eq!(names(&first, app, 7..=7), "7: template/rtl/getFileName().");
    assert_eq!(
        names(&first, app, 10..=10),
        "10: template/CodeGen/generate()."
    );
    // This is a module export, not a member of the sibling's private Parser alias.
    assert_eq!(
        names(&first, app, 9..=9),
        "9: ?Parser template/Parser/parse()."
    );
    for changed in [
        parser.replace("[parse]", "[]"),
        parser.replace("parse :", "other :"),
        parser.replace("imports []", "imports [Other.{ parse }]"),
        format!("{parser}parse = 0\n"),
        format!("{parser}    (parse, _) <- take byte\n"),
    ] {
        files.insert(sibling.to_owned(), changed);
        let next = run(&Roc, &files, Some(&first));
        assert_eq!(next.documents, run(&Roc, &files, None).documents);
        assert!(names(&next, app, 9..=9).ends_with(" ?parse"));
    }
}

#[test]
fn legacy_implements_records_reference_only_bare_file_values() {
    let code = r#"interface Codec exposes [Codec] imports []
Codec := {}
    implements [
        Writer { write: encode, alias: Other.encode, wrapped: encode(1), read: missing },
        Reader { read: decode },
    ]
encode : U16 -> U16
encode = \num -> num
decode = Decode.custom
write = 1
"#;
    let path = "app/Codec.roc";
    let copy = "docs/app/Codec.roc";
    let run = resolve(&[(path, code), (copy, code)]);
    for path in [path, copy] {
        let module = path.trim_end_matches(".roc");
        assert_eq!(
            names(&run, path, 4..=5),
            format!(
                "4: ?Writer {module}/encode(). ?encode ?encode ?missing\n5: ?Reader {module}/decode."
            )
        );
    }
    for changed in [
        code.replace("decode = Decode.custom", "decode : U16"),
        code.replace("decode =", "    decode ="),
        format!("{code}decode = 2\n"),
        code.replace("implements", "register"),
        code.replace(
            "interface Codec exposes [Codec] imports []",
            "module [Codec]",
        ),
    ] {
        let run = resolve(&[(path, &changed), (copy, code)]);
        assert_eq!(names(&run, path, 5..=5), "5: ?Reader ?decode", "{changed}");
    }
}

#[test]
fn inline_implements_list_patterns_reference_the_registered_file_value() {
    let path = "package/Arg.roc";
    let code = r#"module [Arg]
Arg := [Unix (List U8), Windows (List U16)] implements [Eq, Inspect { to_inspector: arg_inspector }]

arg_inspector : Arg -> Inspector f where f implements InspectFormatter
arg_inspector = |arg| Inspect.str(display(arg))
"#;
    let run = resolve(&[(path, code)]);
    let doc = &run.documents[path];
    for (row, column) in [(2, 85), (4, 1), (5, 1)] {
        let mut sites = doc
            .occurrences
            .iter()
            .filter(|occ| occ.place.start_line + 1 == row && occ.place.start_column + 1 == column);
        let site = sites.next().expect("arg_inspector");
        assert!(sites.next().is_none());
        assert_eq!(site.is_definition, row == 5);
        assert_eq!(site.place.end_column - site.place.start_column, 13);
        assert_eq!(
            doc.symbols[site.symbol as usize],
            "frigg roc . . package/Arg/arg_inspector()."
        );
    }

    // Keep a unique, ordinarily annotated assignment in the syntax controls.
    let plain = code.replace(" where f implements InspectFormatter", "");
    for changed in [
        plain.replace("implements", "register"),
        plain.replace(": arg_inspector }", ": Other.arg_inspector }"),
        plain.replace(": arg_inspector }", ": arg_inspector(1) }"),
        format!("{code}arg_inspector = 0\n"),
    ] {
        let run = resolve(&[(path, &changed)]);
        assert!(
            !names(&run, path, 2..=2).contains("/arg_inspector"),
            "{changed}"
        );
    }
}

#[test]
fn legacy_tuple_calls_in_branch_records_are_not_type_variables() {
    let code = r#"interface Codec exposes [read] imports []
pack = \(a, b) -> a
read = Decode.custom
    \bytes ->
        when bytes is
            [a, b, ..] -> { value: Good (pack (a, b)), rest: bytes }
            _ -> { value: Bad Short, rest: bytes }
next = Decode.custom
    \bytes ->
        when bytes is
            [a, b, ..] ->
                { value: Good (join (a, b)), rest: bytes }
            _ -> { value: Bad Short, rest: bytes }
join = \(a, b) -> b
"#;
    let path = "app/Codec.roc";
    let copy = "docs/app/Codec.roc";
    let run = resolve(&[(path, code), (copy, code)]);
    for path in [path, copy] {
        let doc = &run.documents[path];
        for (name, line, column) in [("pack", 6, 42), ("join", 12, 32)] {
            let target = format!("frigg roc . . {}/{name}().", path.trim_end_matches(".roc"));
            let uses = doc
                .occurrences
                .iter()
                .filter(|occ| !occ.is_definition && doc.symbols[occ.symbol as usize] == target);
            let sites = uses.map(|occ| (occ.place.start_line + 1, occ.place.start_column + 1));
            assert_eq!(sites.collect::<Vec<_>>(), [(line, column)]);
        }
    }
    for changed in [
        code.replace("\\bytes ->", "\\bytes, pack ->"),
        code.replace("[a, b, ..]", "[pack, b, ..]"),
        code.replace("pack =", "other ="),
        code.replace("pack = \\(a, b) -> a", "pack = 1"),
        format!("{code}pack = \\x -> x\n"),
    ] {
        let run = resolve(&[(path, &changed), (copy, code)]);
        let arm = names(&run, path, 6..=6);
        assert!(arm.ends_with("?pack"), "{arm}");
        assert!(names(&run, path, 12..=12).contains("app/Codec/join()."));
    }
    let qualified = code.replace("Good (pack", "Good (Other.pack");
    let run = resolve(&[(path, &qualified)]);
    assert!(!names(&run, path, 6..=6).contains("/pack"));
}

#[test]
fn legacy_result_fields_recover_only_unshadowed_calls_and_keep_dropped_heads_open() {
    let code = r#"interface Parser exposes [sequence] imports []
sequence =
    (item, _) <- scan input (stop "a")
        |> begin (stop "b")
        |> try
    (list, _) <-
        scan input (stop "d")
        |> try
    (body, _) <- scan node (stop "c")
        |> map
    Pair {
        item: decode item,
        list: decode list,
        body: body,
    }
decode = \bytes -> bytes
"#;
    let path = "example/Parser.roc";
    let copy = "docs/example/Parser.roc";
    let run = resolve(&[(path, code), (copy, code)]);
    for path in [path, copy] {
        let doc = &run.documents[path];
        let target = format!("frigg roc . . {}/decode().", path.trim_end_matches(".roc"));
        let sites: Vec<_> = doc
            .occurrences
            .iter()
            .filter(|occ| doc.symbols[occ.symbol as usize] == target)
            .map(|occ| {
                (
                    occ.place.start_line + 1,
                    occ.place.start_column,
                    occ.place.end_column,
                    occ.is_definition,
                )
            })
            .collect();
        assert_eq!(
            sites,
            [(12, 14, 20, false), (13, 14, 20, false), (16, 0, 6, true)]
        );
        // The retry masks all three patterns. Only the value after each
        // colon belongs to its local, never the identically spelled label.
        for (line, value) in [(3, (12, 21)), (6, (13, 21)), (9, (14, 14))] {
            let binding = doc
                .occurrences
                .iter()
                .find(|o| {
                    o.is_definition && o.place.start_line + 1 == line && o.place.start_column == 5
                })
                .expect("a tuple binding");
            assert!(doc.symbols[binding.symbol as usize].starts_with("local "));
            let uses: Vec<_> = doc
                .occurrences
                .iter()
                .filter(|o| !o.is_definition && o.symbol == binding.symbol)
                .map(|o| (o.place.start_line + 1, o.place.start_column))
                .collect();
            assert_eq!(uses, [value]);
        }
    }
    for changed in [
        code.replace("(list, _)", "(item, _)"),
        code.replace("    Pair {", "    item = other\n    Pair {"),
        code.replace("    Pair {", "    Pair\n    (item, _) <-\n        {"),
        code.replace("        list: decode", "list: decode"),
        code.replace("decode item,", "\"decode item\","),
        code.replace("decode item,", "decode obj.item,"),
    ] {
        let run = resolve(&[(path, &changed)]);
        assert!(!names(&run, path, 12..=15).contains(" 3:5"));
    }
    // The parser treats the first head as a type variable and drops the
    // second one entirely. Neither can disappear when the proof fails.
    for changed in [
        code.replace("(item, _)", "(decode, _)"),
        code.replace("decode = \\bytes -> bytes", "decode = 12"),
        code.replace(": decode ", ": decode extra "),
        format!("{code}decode = \\x -> 0\n"),
    ] {
        let run = resolve(&[(path, &changed)]);
        let fields = names(&run, path, 12..=13);
        assert!(!fields.contains("/decode"), "{fields}");
        assert_eq!(fields.matches("?decode").count(), 2, "{fields}");
    }
    let partial = code.replace("decode list,", "decode list");
    let run = resolve(&[(path, &partial)]);
    assert!(names(&run, path, 13..=13).contains("?decode"));
    let mixed = code.replace("decode list,", "decode list extra,");
    let run = resolve(&[(path, &mixed)]);
    assert!(names(&run, path, 12..=12).contains("/decode()."));
    assert!(names(&run, path, 13..=13).contains("?decode"));
    for decoy in ["\"decode list\"", "list, # decode list"] {
        let changed = code.replace("decode list", decoy);
        let run = resolve(&[(path, &changed)]);
        assert!(!names(&run, path, 13..=13).contains("decode"));
    }
    for changed in [
        code.replace("decode list", "Other.decode list"),
        code.replace("    }\n", "    } -> v\n"),
    ] {
        let run = resolve(&[(path, &changed)]);
        assert!(!names(&run, path, 13..=13).contains("/decode"));
    }
}

#[test]
fn legacy_continuations_capture_only_their_own_split_binding() {
    let explicit = r#"app "demo" packages { pf: "https://example.org/task" } imports [pf.Task] provides [start] to pf
start = combine a b
combine = \dest, input ->
    left = Encode.bytes input
    Task.await (Read.file dest) \right ->
        Write.file dest (List.concat left right)

outside = (left, right)
left = 0
right = 1
"#;
    let sugar = explicit.replace(
        "Task.await (Read.file dest) \\right ->\n        Write",
        "right <- Read.file dest |> Task.await\n    Write",
    );
    let run = resolve(&[("main.roc", explicit), ("main.sweet.roc", &sugar)]);
    for (path, module, parameter) in [
        ("main.roc", "main", 33),
        ("main.sweet.roc", "main.sweet", 4),
    ] {
        assert_eq!(names(&run, path, 2..=2), format!("2: {module}/combine()."));
        assert!(names(&run, path, 6..=6).ends_with(&format!(" 4:4 5:{parameter}")));
        assert!(!names(&run, path, 4..=5).contains(module));
    }
    assert_eq!(
        names(&run, "main.sweet.roc", 8..),
        "8: main.sweet/left. main.sweet/right."
    );

    let missing = sugar.replace("    left =", "    other =");
    let run = resolve(&[("main.roc", &missing)]);
    assert!(names(&run, "main.roc", 6..=6).ends_with(" ?left 5:4"));

    for changed in [
        explicit.replace("\\dest, input", "\\left, input"),
        explicit.replace("\\right ->", "\\left ->"),
        explicit.replace("        Write", "    Write"),
        sugar.replace("right <-", "left <-"),
        sugar.replace("    right <-", "  right <-"),
        sugar.replace("    Write", "        Write"),
    ] {
        let run = resolve(&[("main.roc", &changed)]);
        assert!(names(&run, "main.roc", 6..=6).ends_with(" ?left ?right"));
    }
    for other in ["obj.left", "Other.left", "\"left\"", "(\\left -> left)"] {
        let changed = sugar.replace("concat left", &format!("concat {other}"));
        let run = resolve(&[("main.roc", &changed)]);
        assert!(!names(&run, "main.roc", 6..=6).contains(" 4:4"));
    }
    let comment = sugar.replace("Write.file dest", "# skipped");
    let run = resolve(&[("main.roc", &comment)]);
    assert!(names(&run, "main.roc", 6..=6).is_empty());
}

#[test]
fn a_legacy_continuation_binds_its_argument_after_the_qualified_task() {
    let code = r#"app "demo" packages { pf: "https://example.org/task" } imports [pf.Task, pf.Clock] provides [run] to pf
run = \dest, value ->
    path = Path.fromStr "output"
    Task.await Clock.next \next ->
        stamp = Clock.toInt next
        send path stamp
outside = next
next = 1
"#;
    let sugar = code.replace(
        "Task.await Clock.next \\next ->\n        stamp",
        "next <- Clock.next |> Task.await\n    stamp",
    );
    let path = "main.roc";
    for (source, column) in [(code, 27), (sugar.as_str(), 4)] {
        let run = resolve(&[(path, source)]);
        assert_eq!(names(&run, path, 5..=5), format!("5: 4:{column}"));
        assert_eq!(names(&run, path, 7..=7), "7: main/next.");
        let doc = &run.documents[path];
        let occurrences = doc.occurrences.iter().filter(|o| {
            o.place.start_line == 3
                && o.place.start_column >= column
                && o.place.start_column < column + 4
        });
        let sites: Vec<_> = occurrences
            .map(|o| (o.place.start_column, o.is_definition))
            .collect();
        assert_eq!(sites, [(column, true)]);
        assert!(!names(&run, path, 4..=4).contains(&format!(" 4:{column}")));
        for changed in [
            source.replace("toInt next", "toInt clock.next"),
            source.replace("toInt next", "toInt \"next\""),
            source.replace("stamp =", "next ="),
            source.replace("    stamp =", "stamp ="),
        ] {
            let run = resolve(&[(path, &changed)]);
            assert!(
                !names(&run, path, 5..=5).contains(&format!(" 4:{column}")),
                "{changed}"
            );
        }
    }
}

#[test]
fn legacy_continuation_keeps_the_following_declarations_and_passed_handler() {
    let code = r#"app "demo" packages { pf: "https://example.org/task" } imports [pf.Task] provides [main] to pf
log = \msg, val -> combine "x" msg
combine = \dest, msg ->
    left = Str.toUtf8 msg
    Task.await (Read.file dest) \existingBytes ->
        Write.file dest (List.concat left existingBytes)

main =
    Task.onErr
        (log "value" 42)
        handleErr

handleErr = \err ->
    Stdout.line "error""#;
    let path = "logger/main.roc";
    let copy = "docs/logger/main.roc";
    let crlf = code.replace('\n', "\r\n");
    let run = resolve(&[(path, code), (copy, &crlf)]);
    for path in [path, copy] {
        let module = path.trim_end_matches(".roc");
        assert!(names(&run, path, 2..=2).ends_with(&format!(" {module}/combine().")));
        assert!(names(&run, path, 6..=6).ends_with(" 4:4 5:33"));
        assert_eq!(names(&run, path, 10..=10), format!("10: {module}/log()."));
        assert_eq!(
            names(&run, path, 11..=11),
            format!("11: {module}/handleErr().")
        );
        let doc = &run.documents[path];
        let sites = doc.occurrences.iter().filter(|occ| {
            let symbol = &doc.symbols[occ.symbol as usize];
            symbol.ends_with("/handleErr().") || occ.is_definition && symbol.ends_with("/main.")
        });
        let places = sites.map(|occ| {
            let p = occ.place;
            (
                p.start_line + 1,
                p.start_column,
                p.end_column,
                occ.is_definition,
            )
        });
        assert_eq!(
            places.collect::<Vec<_>>(),
            [(8, 0, 4, true), (11, 8, 17, false), (13, 0, 9, true)]
        );
    }

    let repeated = code.replace("    Task.onErr", "    log \"first\"\n    Task.onErr");
    let run = resolve(&[(path, &repeated)]);
    for line in [9, 11] {
        assert_eq!(
            names(&run, path, line..=line),
            format!("{line}: logger/main/log().")
        );
    }
    for shadow in ["main = \\log ->", "main =\n    log = other"] {
        let changed = code.replace("main =", shadow);
        let run = resolve(&[(path, &changed)]);
        let refs = names(&run, path, 9..);
        assert!(!refs.contains("/log()."), "{shadow}: {refs}");
    }

    let (before, after) = code.split_once("main =").expect("main declaration");
    for changed in [
        format!("{before}        \"\"\"\nmain ={after}\n        \"\"\"\n"),
        code.replace("main =", "# main =")
            .replace("handleErr =", "# handleErr ="),
        code.replace("handleErr =", "    handleErr ="),
    ] {
        let run = resolve(&[(path, &changed), (copy, code)]);
        assert!(
            !run.documents[path]
                .symbols
                .iter()
                .any(|s| s.contains("/handleErr")),
            "{changed}"
        );
    }
}

#[test]
fn legacy_piped_list_applications_keep_each_unshadowed_callee() {
    let code = r#"interface Case exposes [run] imports []
run =
    (x, y) <- get field (choose [decode "left", decode "right"])
        |> finish
    x
choose = \items -> items
decode = \s -> s
"#;
    let calls = |source: &str| {
        let run = resolve(&[("Case.roc", source)]);
        names(&run, "Case.roc", 3..=3)
    };
    assert_eq!(
        calls(code),
        "3: Case/choose(). Case/decode(). Case/decode()."
    );
    for changed in [
        code.replace("run =", "run = \\decode ->"),
        code.replace("run =", "run = |decode|"),
        code.replace("(x, y)", "(x, decode)"),
        code.replace("decode = \\s -> s", "decode = 0"),
    ] {
        assert!(
            calls(&changed).ends_with(" Case/choose(). ?decode ?decode"),
            "{changed}"
        );
    }
    let outer = code.replace("run =", "run = \\choose ->");
    assert!(calls(&outer).ends_with(" ?choose Case/decode(). Case/decode()."));
    for changed in [
        code.replace("|> finish", "-> finish"),
        code.replace("get field", "when field is"),
        code.replace("choose [", "choose extra ["),
        code.replace("decode \"left\"", "decode extra \"left\""),
    ] {
        assert!(
            calls(&changed).ends_with(" ?choose ?decode ?decode"),
            "{changed}"
        );
    }
}

#[test]
fn legacy_piped_list_call_split_after_a_lambda_head() {
    let code = r#"interface Case exposes [run] imports []
run = \input ->
    scan input ['a', 'b']
    |> Result.try skip
    |> Result.try \rest -> scan rest ['c', 'd']
scan = \s, chars -> s
"#;
    let calls = |source: &str, lines| {
        let run = resolve(&[("Case.roc", source)]);
        names(&run, "Case.roc", lines)
    };
    assert_eq!(calls(code, 3..=5), "3: Case/scan().\n5: Case/scan().");
    for changed in [
        code.replace("\\input ->", "\\scan ->"),
        code.replace("scan = \\s, chars -> s", "scan = 0"),
        format!("{code}scan = \\x -> x\n"),
        format!("{code}broken = (\nscan = \\x -> x\n"),
        code.replace("scan input", "Other.scan input"),
        code.replace("scan input", "scan is"),
        code.replace("scan input", "scan extra input"),
        code.replace("scan input", "scan\n        input"),
        code.replace("scan input ['a', 'b']", "scan"),
        code.replace("|> Result.try skip", "-> Result.try skip"),
    ] {
        assert_eq!(calls(&changed, 3..=3), "3: ?scan", "{changed}");
    }
}

#[test]
fn legacy_bare_list_applications_split_after_the_declaration_head() {
    let code = r#"interface Case exposes [run] imports []
choose = \items -> items
decode = \s -> s
run =
    choose [decode 'x', decode '\t', decode '\n']
    |> finish
"#;
    let calls = |source: &str| {
        let run = resolve(&[("Case.roc", source)]);
        names(&run, "Case.roc", 5..=5)
    };
    assert_eq!(
        calls(code),
        "5: Case/choose(). Case/decode(). Case/decode(). Case/decode()."
    );
    for changed in [
        code.replace("run =", "run = \\decode ->"),
        code.replace("run =", "run = |decode|"),
        code.replace("decode = \\s -> s", "decode = 0"),
        code.replace("choose = \\items -> items", "decode = \\other -> other"),
        code.replace("choose [", "Other.choose ["),
        code.replace("decode 'x'", "Other.decode 'x'"),
        code.replace("choose [", "pass choose ["),
        code.replace("decode 'x'", "decode extra 'x'"),
        code.replace("|> finish", "-> finish"),
    ] {
        assert!(!calls(&changed).contains("Case/decode()."), "{changed}");
    }

    // Classification also needs the head, which already has a lexical link.
    let heads = |source: &str| {
        let tree = frigg_syntax::Parser::new(frigg_grammar_roc::LANGUAGE.into())
            .parse(source)
            .expect("Roc tree");
        let root = tree.root_node();
        root.named_children()
            .zip(root.named_children().skip(1))
            .filter_map(|(prev, node)| {
                frigg_scip_roc::legacy_list_callees(node, Some(prev), source)
            })
            .flatten()
            .map(|id| id.start_position().column)
            .collect::<Vec<_>>()
    };
    assert_eq!(heads(code), [4, 12, 24, 37]);
    for changed in [
        code.replace("choose [", "pass choose ["),
        code.replace("choose [", "Other.choose ["),
        code.replace("decode 'x'", "decode"),
        code.replace("|> finish", "| > finish"),
        code.replace("choose [", "when values is [")
            .replace("|> finish", "-> finish"),
    ] {
        assert!(heads(&changed).is_empty(), "{changed}");
    }
}

#[test]
fn a_damaged_list_argument_keeps_the_values_passed_to_the_function() {
    let code = r#"interface Case exposes [run] imports []
join = \x, y ->
    when (x, y) is
        (_, Tag { a, b, c }) ->
            List.append x (Tag { a, b, c: f c })
        (_, End) ->
            res = Done {
            }
            res
run =
    choose [
        first,
        second,
        third,
    ]
first = 1
second = 2
third = 3
choose = \items -> items
"#;
    let values = |source: &str| {
        let run = resolve(&[("Case.roc", source)]);
        names(&run, "Case.roc", 12..=14)
    };
    assert_eq!(
        values(code),
        "12: Case/first.\n13: Case/second.\n14: Case/third."
    );
    assert!(!values(&code.replace("second,", "Other.second,")).contains("Case/second."));
    assert!(!values(&format!("{code}second = 4\n")).contains("Case/second."));
}

#[test]
fn legacy_else_call_split_after_a_damaged_then_needs_an_unshadowed_lambda() {
    let code = r#"interface Case exposes [run] imports []
run =
    (item, flag) <- consume value
    pick =
        if flag then
            \s -> Keep { s, rest: [] }
        else
            consume other
    pick
consume = \x -> x
"#;
    let arm = |source: &str| {
        let run = resolve(&[("Case.roc", source)]);
        names(&run, "Case.roc", 8..=8)
    };
    assert_eq!(arm(code), "8: Case/consume().");
    let sibling = code.replace("\\s -> Keep { s,", "\\consume -> Keep { consume,");
    assert_eq!(arm(&sibling), "8: Case/consume().");
    for changed in [
        code.replace("run =", "run = \\consume ->"),
        code.replace("run =", "run = |consume|"),
        code.replace("(item, flag)", "(consume, flag)"),
        code.replace("(item, flag) <- consume value", "consume = other"),
        code.replace("consume other", "consume\n            other"),
        code.replace("consume other", "consume as other"),
        code.replace("consume other", "Other.consume other"),
        code.replace("consume = \\x -> x", "consume = 0"),
        format!("{code}consume = \\y -> y\n"),
    ] {
        assert_eq!(arm(&changed), "8: ?consume", "{changed}");
    }
}

#[test]
fn legacy_then_arguments_use_their_own_when_branch() {
    let code = r#"view =
    when elem.op is
        Insertion ->
            diffLine = "+"
            if colorize then
                colorizeText GreenFg diffLine
            else
                diffLine
        Deletion ->
            diffLine = "-"
            if colorize then
                colorizeText RedFg diffLine
            else
                diffLine
colorizeText = |_, line| line
"#;
    let run = resolve(&[("View.roc", code)]);
    // The parser keeps the last word of the first call, but only the first
    // word of the second. Neither error introduces a binding.
    assert_eq!(
        names(&run, "View.roc", 6..=8),
        "6: View/colorizeText(). 4:12\n8: 4:12"
    );
    assert_eq!(
        names(&run, "View.roc", 12..=14),
        "12: View/colorizeText(). 10:12\n14: 10:12"
    );

    let missing = code.replace("diffLine = \"-\"", "otherLine = \"-\"");
    let run = resolve(&[("View.roc", &missing)]);
    assert_eq!(
        names(&run, "View.roc", 12..=14),
        "12: View/colorizeText(). ?diffLine\n14: ?diffLine"
    );

    // An error that could introduce a binding must still cut off the scope.
    let broken = code.replace("RedFg diffLine", "RedFg err = diffLine");
    let run = resolve(&[("View.roc", &broken)]);
    assert_eq!(names(&run, "View.roc", 14..=14), "14: ?diffLine");
}

#[test]
fn legacy_split_branches_keep_same_named_locals_out_of_the_module() {
    let path = "Steps.roc";
    let code = r#"interface Steps exposes [take, up, down] imports []
take = \@Steps { data: xs, score } ->
    answer =
        first <- List.first xs |> Result.try
        data = dropFirst xs
        changed = @Steps { data, score }
        (changed, first)
    answer

up = \{ data: xs, score } ->
    step = \q, item, idx ->
        if idx == 0 then
            List.set q idx item
        else
            parent = List.get q idx
            when parent is
                Err Missing -> crash "missing"
                Ok value ->
                    if score item < score value then
                        changed = List.set q idx value
                        step changed item idx
                    else
                        List.set q idx item
    step xs

down = \{ data: xs, score } ->
    step = \q, item, idx ->
        left = List.get q idx
        right = List.get q idx
        when (left, right) is
            (Err _, Ok _) -> crash "missing"
            (Ok a, Err _) if score a < score item ->
                changed = List.set q idx a
                step changed item idx

            (Ok a, Ok b) if score a < score item || score b < score item ->
                if score a <= score b then
                    changed = List.set q idx a
                    step changed item idx
                else
                    changed = List.set q idx b
                    step changed item idx

            _ -> List.set q idx item
    step xs

outside = changed
changed = 0
"#;
    let run = resolve(&[(path, code)]);
    let targets = [
        (7, "6:8"),
        (21, "20:24"),
        (34, "33:16"),
        (39, "38:20"),
        (42, "41:20"),
    ];
    for (line, target) in targets {
        let refs = names(&run, path, line..=line);
        assert!(refs.split_whitespace().any(|word| word == target), "{refs}");
    }
    assert_eq!(names(&run, path, 47..), "47: Steps/changed.");

    // An inner lambda still owns its argument. No other use may borrow a
    // declaration from the sibling arm or either of the earlier functions.
    let last = "idx b\n                    step changed";
    let shadow = code.replace(
        last,
        "idx b\n                    step (\\changed -> changed)",
    );
    let run = resolve(&[(path, &shadow)]);
    assert!(names(&run, path, 42..=42).contains(" 42:27"));
    for changed in [
        code.replace("changed = List.set q idx b", "other = List.set q idx b"),
        code.replace(last, "idx b\n                step changed"),
        code.replace(last, "idx b\n                    step value.changed"),
        code.replace("step changed", "step \"changed\""),
    ] {
        let run = resolve(&[(path, &changed)]);
        let refs = names(&run, path, 42..=42);
        for word in refs.split_whitespace() {
            assert!(
                word != "Steps/changed." && !targets.iter().any(|(_, target)| word == *target),
                "{refs}"
            );
        }
        assert_eq!(names(&run, path, 47..), "47: Steps/changed.");
    }
}

#[test]
fn legacy_record_updates_use_local_values_but_not_labels_or_selectors() {
    let code = r#"interface Case exposes [drain] imports []
start = \world, flag ->
    when flag is
        Ok { first, next } ->
            visited = visit world first
            { world &
                seed: next,
                value: visited,
            }
drain = \state, item ->
    { items, count } = state
    event = { count: count + 1, kind: Start item.id }
    updated = items |> Queue.push event
    { state & items: updated, count: count - 1 }

finish = 0
"#;
    let refs = |text: &str| names(&resolve(&[("Case.roc", text)]), "Case.roc", 14..=14);
    assert!(refs(code).contains(" 13:4"));
    for field in ["items: state.updated", "updated: items"] {
        assert!(!refs(&code.replace("items: updated", field)).contains(" 13:4"));
    }
}

#[test]
fn legacy_record_results_keep_their_own_branch_bindings() {
    let path = "Draws.roc";
    let code = r#"interface Draws exposes [choose, step] imports []
start = \world, flag ->
    when flag is
        Ok { first, next } ->
            visited = visit world first
            { world &
                seed: next,
                value: visited,
            }

choose = \{ items, seed }, id ->
    count = List.len items
    if count < 2 then
        Err Empty
    else
        limit = Num.toU32 (count - 1)
        draw = Random.u32 0 limit
        { state: next, value: raw } = draw seed
        index = Num.toU64 (raw)
        found = List.find items (\item -> item.id == id)
        when found is
            Err Missing -> Err (RequestedItemMissing next)
            Ok (i, item) -> Ok { next, pair: { i, item, index } }

step = \world, id ->
    { time, events, seed } = world
    if time > stop then
        world
    else
        { state: middle, value: delay } =
            generate = Random.u32 lo hi
            generate seed
        event = { time: time + delay, kind: Arrive (id + 1) }
        draw = Random.u32 0 1
        { state: next, value: bit } = draw middle
        state =
            if bit == 0 then
                Sick
            else
                Healthy
        patient = { id, state }
        changed = { world & seed: next }
        arrive changed patient

outside = next
"#;
    // The first update swallows both functions; the second `else` ends in
    // the middle of `generate seed`. Each occurrence still needs one owner.
    let run = resolve(&[(path, code)]);
    let doc = &run.documents[path];
    let position = |o: &frigg_scip::Occurrence| (o.place.start_line + 1, o.place.start_column);
    assert!(
        !doc.occurrences
            .iter()
            .any(|o| o.is_definition && (7..=8).contains(&position(o).0))
    );
    for (site, expected) in [
        ((4, 13), &[(5, 34)][..]),
        ((4, 20), &[(7, 22)][..]),
        ((5, 12), &[(8, 23)][..]),
        ((16, 8), &[(17, 28)][..]),
        ((17, 8), &[(18, 38)][..]),
        ((18, 17), &[(22, 53), (23, 33)][..]),
        ((18, 30), &[(19, 27)][..]),
        ((19, 8), &[(23, 56)][..]),
        ((20, 8), &[(21, 13)][..]),
        ((23, 16), &[(23, 47)][..]),
        ((23, 19), &[(23, 50)][..]),
        ((30, 17), &[(35, 43)][..]),
        ((30, 32), &[(33, 31)][..]),
        ((31, 12), &[(32, 12)][..]),
        ((34, 8), &[(35, 38)][..]),
        ((35, 17), &[(42, 34)][..]),
        ((35, 30), &[(37, 15)][..]),
    ] {
        let binding = doc
            .occurrences
            .iter()
            .find(|o| o.is_definition && position(o) == site)
            .expect("a local binding");
        assert!(doc.symbols[binding.symbol as usize].starts_with("local "));
        let refs: Vec<_> = doc
            .occurrences
            .iter()
            .filter(|o| !o.is_definition && o.symbol == binding.symbol)
            .map(position)
            .collect();
        assert_eq!(refs, expected, "references to {site:?}");
    }
    let nested = code.replace(
        "        found =",
        "        chosen =
            when Queue.getAt items index is
                Ok item -> item
                Err Missing -> crash \"missing\"
        found =",
    );
    let run = resolve(&[(path, &nested)]);
    assert!(names(&run, path, 21..=21).contains(" 19:8"));
    assert!(names(&run, path, 27..=27).contains(" 19:8"));
    let qualified = nested.replace("items index is", "items other.index is");
    let run = resolve(&[(path, &qualified)]);
    assert!(!names(&run, path, 21..=21).contains(" 19:8"));
    // The parser inserts a dot in `(MissingEntry nextState)`. Its argument
    // and the next arm's record pun still bind two different variables.
    let arms = code
        .replace(
            "Ok { first, next }",
            "Err Empty -> world
        Err (MissingEntry nextState) -> { world & seed: nextState }
        Ok { first, nextState }",
        )
        .replace("visit world first", "visit world.items first")
        .replace("seed: next,", "seed: nextState,");
    let run = resolve(&[(path, &arms)]);
    assert!(names(&run, path, 5..=5).contains(" 5:26"));
    assert!(names(&run, path, 7..=7).contains(" 6:13"));
    assert!(names(&run, path, 9..=9).contains(" 6:20"));
    assert!(!names(&run, path, 9..=9).contains(" 5:26"));
    let rebound = arms
        .replace("visited", "nextState")
        .replace("world.items first", "world.items nextState");
    let run = resolve(&[(path, &rebound)]);
    assert!(names(&run, path, 7..=7).contains(" 6:20"));
    assert!(names(&run, path, 9..=9).contains(" 7:12"));
    assert!(!names(&run, path, 9..=9).contains(" 6:20"));

    let shadow = code
        .replace("Err Missing", "Err next")
        .replace("Ok (i, item)", "Ok (i, next)");
    let run = resolve(&[(path, &shadow)]);
    assert!(!names(&run, path, 22..=23).contains(" 18:17"));
    for changed in [
        code.replace("seed: next }", "seed: value.next }"),
        code.replace("seed: next }", "seed: \\next -> next }"),
        code.replace("        changed =", "    changed ="),
        code.replace("state: next, value: bit", "state: other, value: bit"),
    ] {
        let run = resolve(&[(path, &changed)]);
        let refs = names(&run, path, 42..=42);
        assert!(
            !refs.contains(" 18:17") && !refs.contains(" 35:17"),
            "{refs}"
        );
    }
}

#[test]
fn split_record_payloads_shadow_module_values_only_in_their_own_arm() {
    let path = "Case.roc";
    let code = r#"interface Case exposes [decode] imports []
before = 1
after = 2
decode = Decode.custom
    \bytes, @Format {} ->
        when List.splitFirst bytes 0 is
            Ok { before, after } ->
                { result: Str.fromUtf8 before |> Result.mapErr \_ -> TooShort, rest: after }
            Err _ -> { result: before, rest: after }
outside = before
"#;
    let run = resolve(&[(path, code)]);
    assert_eq!(
        names(&run, path, 7..),
        "8: 7:17 7:25\n9: Case/before. Case/after.\n10: Case/before."
    );

    // The first argument is lost inside an error. Neither a selector nor a
    // name bound by the following callback belongs to the payload.
    let shadow = code
        .replace("fromUtf8 before", "fromUtf8 obj.before")
        .replace("\\_ -> TooShort", "\\before -> before");
    let run = resolve(&[(path, &shadow)]);
    let refs = names(&run, path, 8..=8);
    assert!(!refs.contains(" 7:17") && refs.contains(" 7:25"), "{refs}");
}

#[test]
fn a_split_legacy_initializer_keeps_its_record_values_local() {
    let path = "Setup.roc";
    let code = r#"interface Setup exposes [init] imports []
key = 20
limit = 99
init =
    key = key
    count = key
    limit = 5
    {
        key: Gen.key key,
        count,
        queue: Store.empty limit,
    }
outside = (key, count, limit)
"#;
    let run = resolve(&[(path, code)]);
    // The first assignment is split at `=`; the next two look like module
    // declarations. Of the three `key`s in the field only the argument is local.
    assert_eq!(names(&run, path, 5..=7), "5: Setup/key.\n6: 5:4");
    let doc = &run.documents[path];
    for (line, expected) in [
        (5, &[(6, 12), (9, 21)][..]),
        (6, &[(10, 8)]),
        (7, &[(11, 27)]),
    ] {
        let binding = doc
            .occurrences
            .iter()
            .find(|o| {
                o.is_definition && o.place.start_line + 1 == line && o.place.start_column == 4
            })
            .expect("a local binding");
        assert!(doc.symbols[binding.symbol as usize].starts_with("local "));
        let uses: Vec<_> = doc
            .occurrences
            .iter()
            .filter(|o| !o.is_definition && o.symbol == binding.symbol)
            .map(|o| (o.place.start_line + 1, o.place.start_column))
            .collect();
        assert_eq!(uses, expected);
    }
    assert_eq!(names(&run, path, 13..), "13: Setup/key. Setup/limit.");

    let multiple = code.replace("empty limit", "empty count limit");
    let run = resolve(&[(path, &multiple)]);
    assert_eq!(names(&run, path, 11..=11), "11: 6:4 7:4");
    let repeated = code.replace("    limit = 5", "    limit = 4\n    limit = 5");
    let run = resolve(&[(path, &repeated)]);
    assert!(names(&run, path, 12..=12).ends_with(" ?limit"));
    assert_eq!(names(&run, path, 14..), "14: Setup/key. Setup/limit.");
    for changed in [
        code.replace("empty limit", "empty item.limit"),
        code.replace("empty limit", "empty (\\limit -> limit)"),
        code.replace("empty limit", "empty \"limit\""),
        code.replace("empty limit", "empty # limit"),
        code.replace("    {", "  {"),
    ] {
        let run = resolve(&[(path, &changed)]);
        assert!(!names(&run, path, 11..=11).contains(" 7:4"));
    }
}

#[test]
fn module_expects_keep_destructured_and_repeated_bindings_local() {
    let path = "Steps.roc";
    let code = "module [value]
value = 1
expect
    { value } = { value: 2 }
    result = value
    result == 2
expect
    result = value
    result == 1
";
    let run = resolve(&[(path, code)]);
    assert_eq!(
        names(&run, path, 5..),
        "5: 4:6\n6: 5:4\n8: Steps/value.\n9: 8:4"
    );
}

#[test]
fn split_legacy_expects_keep_their_own_bindings() {
    let path = "Steps.roc";
    let code = r#"interface Steps exposes [x, step] imports []
x = 7
step = |n| (n, n)
expect
    (s, x) = step x
    (_s, y) = step s
    (x, y) == (7, 7)
expect
    xs = step x
        |> List.first
    xs == x
expect
    limit = 3
    x = step limit
    (step x limit) == x
expect
    limit = 4
    xs = List.map [limit] (\x -> x + limit)
    List.all xs (\x -> x < limit)
expect x == 7
outside = (x, y, xs, limit)
"#;
    let run = resolve(&[(path, code)]);
    // The first RHS still reads the module value. The next initializer and
    // final result can see only declarations in this test, never a later one.
    assert_eq!(
        names(&run, path, 5..=7),
        "5: Steps/step(). Steps/x.\n6: Steps/step(). 5:5\n7: 5:8 6:9"
    );
    assert_eq!(names(&run, path, 11..=11), "11: 9:4 Steps/x.");
    assert_eq!(names(&run, path, 14..=14), "14: Steps/step(). 13:4");
    assert!(names(&run, path, 15..=15).ends_with(" 14:4 13:4 14:4"));
    assert_eq!(
        names(&run, path, 18..),
        "18: 17:4 18:28 17:4\n19: 18:4 19:18 17:4\n20: Steps/x.\n21: Steps/x."
    );

    let shadow = code.replace("limit = 4", "x = 4");
    let run = resolve(&[(path, &shadow)]);
    // The lambda parameter wins, and `limit` cannot escape the previous test.
    assert_eq!(names(&run, path, 19..=19), "19: 18:4 19:18 ?limit");
    let duplicate = code.replace("limit = 3", "x = 3");
    let run = resolve(&[(path, &duplicate)]);
    assert!(names(&run, path, 15..=15).ends_with(" ?x"));
    assert_eq!(names(&run, path, 20..), "20: Steps/x.\n21: Steps/x.");
}

#[test]
fn split_expects_keep_local_annotations_and_nested_record_values() {
    let path = "Steps.roc";
    let code = r#"interface Steps exposes [Count] imports []
Count : U64
expect
    input = 1
    wanted : Count
    wanted = 2
    input != wanted
expect
    state = 1
    List.range { start: At 0, end: Before 10 }
    |> List.walk { state: state, items: [] } \{ state, items }, _ ->
        (next, x) = step state
        { state: next, items: List.append items x }
    |> .items
    |> List.isEmpty
outside = (next, x, wanted)
"#;
    let run = resolve(&[(path, code)]);
    assert_eq!(names(&run, path, 5..=5), "5: 6:4 Steps/Count#");
    assert_eq!(names(&run, path, 7..=7), "7: 4:4 6:4");
    assert_eq!(names(&run, path, 13..=13), "13: ?state 12:9 ?items 12:15");
    assert_eq!(names(&run, path, 16..), "16: ?x");
}

#[test]
fn split_legacy_when_subjects_and_arm_results_use_the_preceding_local() {
    let path = "Case.roc";
    let code = r#"interface Case exposes [take] imports []
take = \state ->
    (key, more) = split state check
    if key == "" then
        Err (Empty state)
    else
        first = skip more
        # when read first is
        when read first 'x' is
            Hit next ->
                second = skip next

                when read second 'y' is
                    Hit start ->
                        Ok start
                    Miss _ ->
                        (value, rest) = parse second \c -> c != ' '
                        Ok ((key, value), rest)
            Miss _ ->
                Ok ((key, ""), first, second)
outside = (first, second)
"#;
    let run = resolve(&[(path, code)]);
    // The block stops at `when`; the inner assignment is split at `=`.
    // Neither local escapes, and the tuple in the inner arm keeps its own ID.
    assert_eq!(names(&run, path, 8..=9), "9: ?when 7:8");
    assert_eq!(names(&run, path, 13..=13), "13: 11:16");
    assert_eq!(names(&run, path, 17..=18), "17: 11:16\n18: 17:25 17:32");
    assert_eq!(names(&run, path, 20..), "20: 7:8");

    let globals = format!("{code}first = 0\nsecond = 0\n");
    let run = resolve(&[(path, &globals)]);
    assert_eq!(names(&run, path, 9..=9), "9: ?when 7:8");
    assert_eq!(names(&run, path, 17..=17), "17: 11:16");
    assert_eq!(
        names(&run, path, 20..),
        "20: 7:8 Case/second.\n21: Case/first. Case/second."
    );
    let shadow = globals.replace("Miss _", "Miss first");
    let run = resolve(&[(path, &shadow)]);
    assert_eq!(names(&run, path, 20..=20), "20: ?first Case/second.");

    for changed in [
        code.replace("first, second)", "obj.first, second)"),
        code.replace("first, second)", "\"first\", second)"),
        code.replace("first, second)", "first, second) as item -> item"),
        code.replace(
            "                Ok ((key, \"\"",
            "            Ok ((key, \"\"",
        ),
        code.replace(
            "Ok ((key, \"\"",
            "first = other\n                Ok ((key, \"\"",
        ),
    ] {
        let run = resolve(&[(path, &changed)]);
        let refs = names(&run, path, 19..);
        assert!(!refs.contains(" 7:8") && !refs.contains(" 11:16"), "{refs}");
    }
    for changed in [
        code.replace("Miss _", "Miss second"),
        code.replace("parse second", "parse obj.second"),
        code.replace("parse second \\c", "parse input \\second"),
        code.replace("parse second", "parse other # second"),
    ] {
        let run = resolve(&[(path, &changed)]);
        assert!(!names(&run, path, 16..).contains(" 11:16"));
    }
}

#[test]
fn split_when_payloads_feed_only_their_own_first_assignment() {
    let path = "Case.roc";
    let code = r#"interface Case exposes [take] imports []
take = \state ->
    (key, more) = split state check
    if key == "" then
        Err (Empty state)
    else
        first = skip more
        when read first 'x' is
            Hit next ->
                second = skip next
                when read second 'y' is
                    Hit start ->
                        (value, rest) = parse start \c -> c != ' '
                        Ok (value, rest)
                    Miss _ ->
                        Err start
            Miss _ ->
                Err next
outside = (next, start)
"#;
    let run = resolve(&[(path, code)]);
    assert_eq!(
        names(&run, path, 9..=13),
        "10: ?skip 9:16\n11: 10:16\n13: 12:24"
    );

    let globals = format!("{code}next = 0\nstart = 0\n");
    let run = resolve(&[(path, &globals)]);
    assert_eq!(names(&run, path, 13..=13), "13: 12:24");
    assert_eq!(
        names(&run, path, 14..),
        "14: 13:25 13:32\n16: ?Err Case/start.\n18: ?Err Case/next.\n19: Case/next. Case/start."
    );
    for changed in [
        code.replace("parse start", "parse obj.start"),
        code.replace("parse start \\c", "parse input \\start"),
        code.replace("(value, rest) =", "(start, rest) ="),
        code.replace("Hit start", "Hit start other"),
    ] {
        let run = resolve(&[(path, &changed)]);
        assert!(!names(&run, path, 13..).contains(" 12:24"));
    }
}

#[test]
fn legacy_split_tuple_bindings_belong_to_their_own_arm() {
    let path = "Steps.roc";
    let code = r#"interface Steps exposes [take] imports []
take = \state ->
    when symbol state 'x' is
        Ok start ->
            (value, rest) = parse start \byte -> byte != 'x'

            symbol rest 'x'
            |> Result.map \end ->
                ((state, value), end)

        Err _ ->
            (value, rest) = parse value \byte -> byte != ' '

            Ok ((state, value), rest)

outside = (value, rest)
value = 0
symbol = |_, _| 0
parse = |_, _| (0, 1)
"#;
    let run = resolve(&[(path, code)]);
    // The first tuple is an expression before a stray `=`, the second a
    // file-level pattern. Neither introduces module values or scopes its RHS.
    assert_eq!(
        names(&run, path, 5..=9),
        "5: Steps/parse().\n7: Steps/symbol(). 5:20\n9: 5:13 8:27"
    );
    assert_eq!(
        names(&run, path, 12..=14),
        "12: Steps/parse(). Steps/value.\n14: 12:13 12:20"
    );
    assert_eq!(names(&run, path, 16..), "16: Steps/value.");

    let global = format!("{code}end = 1\nout = end\n");
    let run = resolve(&[(path, &global)]);
    assert_eq!(names(&run, path, 8..=9), "9: 5:13 8:27");
    assert_eq!(names(&run, path, 21..), "21: Steps/end.");
    let pattern = code.replace("((state, value), end)", "(end, next) = split state");
    let run = resolve(&[(path, &pattern)]);
    assert!(!names(&run, path, 9..=9).contains(" 8:27"));

    let shadow = code.replace("\\end ->", "\\value ->");
    let run = resolve(&[(path, &shadow)]);
    assert_eq!(names(&run, path, 8..=9), "9: 8:27");
    let dedent = code.replace("            Ok ((", "        Ok ((");
    let run = resolve(&[(path, &dedent)]);
    assert_eq!(names(&run, path, 14..=14), "14: Steps/value.");

    // The tag's argument survives only as an error in the result tuple.
    // The initializer and outside use must still refer to the module value.
    let tagged = code.replace("((state, value), rest)", "(Text value, rest)");
    let run = resolve(&[(path, &tagged)]);
    assert_eq!(
        names(&run, path, 12..),
        "12: Steps/parse(). Steps/value.\n14: 12:13 12:20\n16: Steps/value."
    );
    for changed in [
        tagged.replace("Text value, rest", "Text item.value, item.rest"),
        tagged.replace("Text value, rest", "Text (\\value -> value), other"),
        tagged.replace("            Ok (Text", "        Ok (Text"),
        tagged.replace(
            "Ok (Text value, rest)",
            "when other is\n                Ok (Text value, rest)\n                    if ready -> value",
        ),
    ] {
        let run = resolve(&[(path, &changed)]);
        let refs = names(&run, path, 14..=15);
        assert!(!refs.contains(" 12:") && !refs.contains(" 5:"), "{refs}");
    }
}

#[test]
fn split_tuple_bindings_reach_the_arguments_of_tagged_results() {
    let path = "Case.roc";
    let code = r#"interface Case exposes [take] imports []
take = \state ->
    (label, first) = parse state check
    if absent label then
        Err Empty
    else
        (items, rest) = read first parse
        index = advance rest
        (body, next) = ([], index)
        when finish next is
            Found (key, tail) if key == label ->
                if closed then
                    Err (Bad label)
                else
                    Ok (Group label items body, tail)
            Empty _ if closed ->
                Ok (Group label items body, next)

outside = (label, items, body, next)
items = 0
check = |x| x
parse = |_, _| (0, 1)
"#;
    let run = resolve(&[(path, code)]);
    assert_eq!(
        names(&run, path, 3..=4),
        "3: Case/parse(). Case/check().\n4: 3:5"
    );
    assert_eq!(names(&run, path, 7..=8), "7: 3:12 Case/parse().\n8: 7:16");
    assert_eq!(names(&run, path, 10..=11), "10: 9:15\n11: 11:19 3:5");
    assert!(names(&run, path, 13..=13).ends_with(" 3:5"));
    assert!(names(&run, path, 15..=15).ends_with(" 3:5 7:9 9:9 11:24"));
    assert!(names(&run, path, 17..=17).ends_with(" 3:5 7:9 9:9 9:15"));
    assert_eq!(names(&run, path, 19..=19), "19: ?label Case/items. ?body");

    let shadow = code.replace("key", "items");
    let run = resolve(&[(path, &shadow)]);
    assert!(names(&run, path, 15..=15).ends_with(" 3:5 11:19 9:9 11:26"));
    assert!(names(&run, path, 17..=17).ends_with(" 3:5 7:9 9:9 9:15"));
    let split = shadow.replace("tail) if", "tail)\n                if");
    let run = resolve(&[(path, &split)]);
    assert!(!names(&run, path, 11..=16).contains(" 7:9"));
    assert!(names(&run, path, 18..=18).contains(" 7:9"));
    let rhs = code.replace("read first parse", "read first parse\n            items");
    let run = resolve(&[(path, &rhs)]);
    assert_eq!(names(&run, path, 8..=8), "8: Case/items.");
    assert!(names(&run, path, 16..=16).contains(" 7:9"));
    for rebound in ["items <- step state", "items = \\arg -> arg"] {
        let changed = code.replace("advance rest", &format!("advance rest\n        {rebound}"));
        let run = resolve(&[(path, &changed)]);
        assert!(!names(&run, path, 9..=18).contains(" 7:9"));
    }

    // Leave the first result intact: a rejected argument must not disable
    // recovery of a different arm or borrow its shadow.
    for changed in [
        code.replace("items body, next", "obj.items body, next"),
        code.replace("items body, next", "\"items\" body, next"),
        code.replace("items body, next", "(\\items -> items) body, next"),
        code.replace("Empty _ if closed", "Empty items if closed"),
        code.replace("\n                Ok (Group", "\n    Ok (Group"),
        code.replace("\n                Ok (Group", "\n            Ok (Group"),
        code.replace("closed ->\n", "closed ->\n                \\items ->\n    "),
        code.replace("closed ->\n", "closed ->\n                |items|\n    "),
    ] {
        let run = resolve(&[(path, &changed)]);
        assert!(names(&run, path, 15..=15).contains(" 7:9"));
        let refs = names(&run, path, 17..=18);
        assert!(!refs.contains(" 7:9"), "{refs}");
    }
}

#[test]
fn legacy_tagged_tuple_owns_the_inline_update_and_its_result() {
    let path = "Sim.roc";
    let code = r#"interface Sim exposes [drain] imports []
drain = \world ->
    next = world.events |> Queue.pop
    when next is
        Err Empty -> world
        Ok (rest, event) ->
            updated = step { world & event: event.rest, rest: rest } event
            drain updated
        Err Failed -> updated

outside = (rest, event, updated)
"#;
    let run = resolve(&[(path, code)]);
    let doc = &run.documents[path];
    let position = |o: &frigg_scip::Occurrence| (o.place.start_line + 1, o.place.start_column);
    // Neither field labels, the selector, nor names in the sibling arm and
    // next declaration refer to these bindings.
    for (binding, expected) in [
        ((6, 12), &[(7, 62)][..]),
        ((6, 18), &[(7, 44), (7, 69)][..]),
        ((7, 12), &[(8, 18)][..]),
    ] {
        let def = doc
            .occurrences
            .iter()
            .find(|o| o.is_definition && position(o) == binding)
            .expect("an arm binding");
        assert!(doc.symbols[def.symbol as usize].starts_with("local "));
        let refs: Vec<_> = doc
            .occurrences
            .iter()
            .filter(|o| !o.is_definition && o.symbol == def.symbol)
            .map(position)
            .collect();
        assert_eq!(refs, expected, "references to {binding:?}");
    }

    let rebound = code.replace("updated", "event");
    let run = resolve(&[(path, &rebound)]);
    assert_eq!(names(&run, path, 7..=7).matches(" 6:18").count(), 2);
    assert!(names(&run, path, 8..=8).contains(" 7:12"));
    for changed in [
        code.replace("drain updated", "drain world.updated"),
        code.replace("            drain updated", "        drain updated"),
        code.replace("drain updated", "other = world\n            drain updated"),
    ] {
        let run = resolve(&[(path, &changed)]);
        assert_eq!(names(&run, path, 7..=7).matches(" 6:18").count(), 2);
        assert!(!names(&run, path, 8..).contains(" 7:12"));
    }
}

#[test]
fn legacy_tagged_tuples_scope_the_guard_and_each_result_separately() {
    let path = "Queue.roc";
    let code = r#"interface Queue exposes [take] imports []
take = \items ->
    when peek items is
        Found (ticket, tail) if ticket == wanted ->
            if paused then
                Err (TooEarly wanted)
            else
                Ok (Batch wanted items, tail)

        Found (ticket, _) ->
            Err (Unexpected wanted ticket)

        Empty ->
            Err Missing

other = \items ->
    first <- pop items |> Result.try
    (ticket, rest) = split first
    (ticket, rest)
"#;
    let run = resolve(&[(path, code)]);
    let doc = &run.documents[path];
    // The parser reads one payload as an expression and the other as a
    // declaration inside an error. Neither may use the later function's tuple.
    let position = |o: &frigg_scip::Occurrence| (o.place.start_line + 1, o.place.start_column);
    for (binding, usage) in [
        ((4, 15), (4, 32)),
        ((4, 23), (8, 40)),
        ((10, 15), (11, 35)),
        ((18, 5), (19, 5)),
    ] {
        let definition = doc
            .occurrences
            .iter()
            .find(|o| o.is_definition && position(o) == binding)
            .expect("a tuple binding");
        let refs: Vec<_> = doc
            .occurrences
            .iter()
            .filter(|o| o.symbol == definition.symbol && !o.is_definition)
            .map(position)
            .collect();
        assert_eq!(refs, [usage], "references to {binding:?}");
    }

    // Other recovery paths can also see this call. They must not add a
    // second target for the same span, even when only an argument survives.
    for call in ["ticket items", "Ok (ticket items)", "report Failure ticket"] {
        let changed = code.replace("Err (TooEarly wanted)", call);
        let run = resolve(&[(path, &changed)]);
        let refs = names(&run, path, 6..=6);
        assert_eq!(refs.matches(" 4:15").count(), 1, "{refs}");
        assert!(
            !refs.contains("Queue/ticket.") && !refs.contains("?ticket"),
            "{refs}"
        );
    }

    let nested = code.replace(
        "Err (Unexpected wanted ticket)",
        "when peek items is\n                Found (ticket, _)\n                    if ready -> Err ticket",
    );
    let run = resolve(&[(path, &nested)]);
    assert!(!names(&run, path, 12..=13).contains(" 10:15"));

    for changed in [
        code.replace("ticket, _", "other, _"),
        code.replace("ticket, _", "ticket, ticket"),
        code.replace("            Err (Unexpected", "        Err (Unexpected"),
        code.replace("wanted ticket)", "wanted item.ticket)"),
        code.replace("wanted ticket)", "wanted \"ticket\")"),
        code.replace("wanted ticket)", "wanted (\\ticket -> ticket))"),
    ] {
        let run = resolve(&[(path, &changed)]);
        let refs = names(&run, path, 11..=11);
        assert!(
            !refs.contains(" 4:15") && !refs.contains(" 10:15") && !refs.contains("Queue/ticket."),
            "{refs}"
        );
    }
}

#[test]
fn legacy_backpass_arguments_belong_to_their_own_tagged_arm() {
    let path = "Report.roc";
    let code = r#"interface Report exposes [go] imports []
msg = "outer"
other = msg
go = \first ->
    when first is
        Ok next ->
            Task.attempt next \second ->
                when second is
                    Ok x ->
                        {} <- Log.write (format {} x x) |> await
                        Task.ok {}
                    Err msg ->
                        {} <- Stderr.line msg |> await
                        Task.err 1
        Err msg ->
            {} <- Stderr.line msg |> await
            Task.err 1
"#;
    // The grouped call can swallow both arms into one error. Without it,
    // the parser lifts both patterns and arguments to file expressions.
    for source in [code.to_owned(), code.replace("(format {} x x)", "x")] {
        let run = resolve(&[(path, &source)]);
        assert_eq!(names(&run, path, 3..=3), "3: Report/msg.");
        let doc = &run.documents[path];
        let pos = |o: &frigg_scip::Occurrence| (o.place.start_line + 1, o.place.start_column);
        for (binding, usage) in [((12, 24), (13, 42)), ((15, 12), (16, 30))] {
            let def = doc
                .occurrences
                .iter()
                .find(|o| o.is_definition && pos(o) == binding)
                .expect("a tagged arm binding");
            assert!(doc.symbols[def.symbol as usize].starts_with("local "));
            let refs: Vec<_> = doc
                .occurrences
                .iter()
                .filter(|o| o.symbol == def.symbol && !o.is_definition)
                .map(pos)
                .collect();
            assert_eq!(refs, [usage]);
        }
    }
    for changed in [
        code.replace("when ", "if "),
        code.replace(" Ok ", "  Ok "),
        code.replace("Err msg ->", "Err other ->"),
        code.replace("line msg", "line value.msg"),
        code.replace("line msg", "line \"msg\""),
        code.replace("    {} <- Stderr", "{} <- Stderr"),
    ] {
        let run = resolve(&[(path, &changed)]);
        let refs = names(&run, path, 12..);
        assert!(
            !refs.contains(" 12:24") && !refs.contains(" 15:12"),
            "{refs}"
        );
    }
}

#[test]
fn legacy_when_bindings_survive_a_disjunction_and_a_split_application() {
    let code = r#"when prev is
    Ok Match ->
        when elem.op is
            _ ->
                prevRange = (latestSeqStart, idx - 1)
                matchingRange = maybeTrimRange prevRange idx contextSize
                rangesUpdated = List.concat ranges matchingRange
                rangesUpdated
    Ok Insertion | Ok Deletion ->
        when elem.op is
            Match ->
                prevRange = (latestSeqStart, idx - 1)
                rangesUpdated = List.append ranges prevRange
                if flag then 1 else 2
"#;
    let run = resolve(&[("Ranges.roc", code)]);
    assert!(names(&run, "Ranges.roc", 6..=6).contains(" 5:16"));
    assert!(names(&run, "Ranges.roc", 7..=7).ends_with(" 6:16"));
    assert!(names(&run, "Ranges.roc", 13..=13).ends_with(" 12:16"));

    // Missing, repeated or misaligned bindings cannot borrow the other arm's local.
    for changed in [
        code.replace(
            "Match ->\n                prevRange",
            "Match ->\n                otherRange",
        ),
        code.replace("rangesUpdated = List.append", "prevRange = List.append"),
        code.replace(
            "    rangesUpdated = List.append",
            "rangesUpdated = List.append",
        ),
    ] {
        let run = resolve(&[("Ranges.roc", &changed)]);
        assert!(names(&run, "Ranges.roc", 6..=6).contains(" 5:16"));
        assert!(names(&run, "Ranges.roc", 13..=13).ends_with(" ?prevRange"));
    }
    for argument in ["item.prevRange", "\"prevRange\""] {
        let changed = code.replace(
            "append ranges prevRange",
            &format!("append ranges {argument}"),
        );
        let run = resolve(&[("Ranges.roc", &changed)]);
        let refs = names(&run, "Ranges.roc", 13..=13);
        assert!(!refs.contains(" 12:16") && !refs.contains(" 5:16"));
    }
}

#[test]
fn a_split_tuple_callback_captures_outer_values_and_returns_its_result() {
    let path = "Window.roc";
    let code = r#"interface Window exposes [trim] imports []
trim = \items, size ->
    if size == 0 then
        []
    else
        limit = size - 1
        (output, _) = List.walkWithIndex items ([], 0) \(acc, start), item, idx ->
            prev = when idx is
                0 -> Err Empty
                _ -> List.get items (idx - 1)
            when prev is
                Ok _ ->
                    if idx == limit then
                        (acc, idx)
                    else
                        (acc, start)
                Err Empty ->
                    if idx == limit then
                        ([], idx)
                    else
                        (acc, idx)
        output
"#;
    let run = resolve(&[(path, code)]);
    for line in [13, 18] {
        assert!(names(&run, path, line..=line).contains(" 6:8"));
    }
    assert_eq!(names(&run, path, 22..=22), "22: 7:9");
    for changed in [
        code.replace(", item, idx", ", limit, idx"),
        code.replace("Ok _ ->", "Ok limit ->"),
        code.replace("== limit", "== item.limit"),
    ] {
        let run = resolve(&[(path, &changed)]);
        assert!(!names(&run, path, 13..=13).contains(" 6:8"));
    }
    let run = resolve(&[(path, &code.replace("        output", "    output"))]);
    assert!(!names(&run, path, 22..=22).contains(" 7:9"));
}

#[test]
fn legacy_conditional_tuples_keep_their_own_branch_binding() {
    let path = "Ranges.roc";
    let code = r#"when prev is
    Ok Match ->
        when elem.op is
            _ ->
                prevRange = (start, idx - 1)
                updated = List.concat ranges prevRange

                if done then
                    (List.append updated (idx, idx), idx)
                else
                    (updated, idx)
    Ok Insertion | Ok Deletion ->
        when elem.op is
            Match ->
                prevRange = (start, idx - 1)
                updated = List.append ranges prevRange
                if done then
                    (List.concat updated (trim (idx, idx) idx size), idx)
                else
                    (updated, idx)
"#;
    let run = resolve(&[(path, code)]);
    let doc = &run.documents[path];
    // Only the first `updated` survives as a declaration. In both arms
    // the parser loses the argument in `then` and keeps the one in `else`.
    let position = |o: &frigg_scip::Occurrence| (o.place.start_line + 1, o.place.start_column);
    for (line, expected) in [(6, [(9, 33), (11, 21)]), (16, [(18, 33), (20, 21)])] {
        let binding = doc
            .occurrences
            .iter()
            .find(|o| o.is_definition && position(o) == (line, 16))
            .expect("a branch binding");
        let refs: Vec<_> = doc
            .occurrences
            .iter()
            .filter(|o| !o.is_definition && o.symbol == binding.symbol)
            .map(position)
            .collect();
        assert_eq!(refs, expected, "references to line {line}");
    }
    for changed in [
        code.replace("updated = List.append", "other = List.append"),
        code.replace(
            "                    (updated, idx)",
            "            (updated, idx)",
        ),
    ] {
        let run = resolve(&[(path, &changed)]);
        let refs = names(&run, path, 18..=20);
        assert!(
            !refs.contains(" 6:16") && !refs.contains(" 16:16"),
            "{refs}"
        );
    }
    for arg in [
        "item.updated",
        "\"updated\"",
        "(\\updated -> updated)",
        "x # updated",
    ] {
        let changed = code.replace("List.concat updated", &format!("List.concat {arg}"));
        let run = resolve(&[(path, &changed)]);
        let refs = names(&run, path, 18..=18);
        assert!(
            !refs.contains(" 6:16") && !refs.contains(" 16:16"),
            "{refs}"
        );
    }
}

#[test]
fn a_broken_grouped_application_requires_a_unique_unshadowed_import() {
    let app = r#"app "demo" packages { pf: "https://example.org/package" }
    imports [Pages.{ render }]
    provides [main] to pf
main =
    when result is
        Ok right ->
            {} <- Out.line (Str.joinWith (render { color: Bool.true } left right) "\n") |> await
            Task.ok {}
        Err _ -> Task.err 1
"#;
    let pages = "interface Pages exposes [render] imports []\nrender = \\opts, x, y -> x\n";
    let linked = |source: &str, module: &str| {
        let run = resolve(&[
            ("main.roc", source),
            ("Pages.roc", module),
            ("docs/Pages.roc", pages),
        ]);
        names(&run, "main.roc", 7..=7).contains("Pages/render().")
    };
    assert!(linked(app, pages));
    assert!(!linked(app, &pages.replace("[render]", "[]")));
    for changed in [
        app.replace("Ok right", "Ok render"),
        app.replace("Pages.{ render }", "Pages"),
        app.replace("Pages.{ render }", "Other.{ render }, Pages.{ render }"),
        format!("{app}render = 1\n"),
    ] {
        assert!(!linked(&changed, pages), "{changed}");
    }
}

#[test]
fn legacy_piped_callback_keeps_the_grouped_argument_call() {
    let code = r#"interface Case exposes [main] imports []
main =
    when Arg.list! is
        _ ->
            if bad then
                Stderr.line! "Error"
                Task.err 1
            else
                templates = read! paths
                if empty then
                    Stdout.line "None"
                else
                    File.writeUtf8! (Path.fromStr "Pages.roc") (compile templates)
                        |> Task.onErr \e -> Task.err e

compile = \templates -> templates
"#;
    let refs = |source: &str| {
        let run = resolve(&[("Case.roc", source)]);
        names(&run, "Case.roc", 13..=13)
    };
    assert!(refs(code).contains("Case/compile()."));
    for changed in [
        code.replace("_ ->", "compile ->"),
        code.replace("main =", "main = |compile|"),
        code.replace("templates =", "compile ="),
        code.replace("(compile templates)", "(pass compile)"),
        code.replace("|> Task.onErr \\e", "| Err e"),
        code.replace("\\templates -> templates", "0"),
        format!("{code}compile = \\x -> x\n"),
    ] {
        assert!(!refs(&changed).contains("Case/compile"), "{changed}");
    }
}

#[test]
fn legacy_grouped_pipe_only_recovers_the_head_not_the_passed_function() {
    let code = r#"interface Case exposes [run] imports []
run = \input ->
    when decode input |> (repeat read) is
        Ok -> Yes
        Err -> No
repeat = \parser -> parser
read = \s -> s
"#;
    let stage = |source: &str| {
        let run = resolve(&[("Case.roc", source)]);
        names(&run, "Case.roc", 3..=3)
    };
    assert_eq!(stage(code), "3: ?when Case/repeat(). ?read");
    for changed in [
        code.replace("\\input ->", "\\repeat ->"),
        code.replace("\\input ->", "|repeat|"),
        code.replace("repeat = \\parser -> parser", "repeat = 0"),
        format!("{code}repeat = \\x -> x\n"),
    ] {
        assert!(stage(&changed).ends_with(" ?repeat ?read"), "{changed}");
    }
    let qualified = code.replace("(repeat read)", "(Other.repeat read)");
    assert_eq!(stage(&qualified), "3: ?when ?repeat Case/read().");
    let local = code
        .replace("\\input ->", "|repeat|")
        .replace("decode input", "repeat(read)");
    assert_eq!(stage(&local), "3: 2:7 Case/read(). ?repeat ?read");
}

#[test]
fn legacy_grouped_call_in_a_dropped_arm_keeps_recursion_unless_shadowed() {
    let code = r#"interface Case exposes [choose] imports []
choose = \choices ->
    when choices is
        [] -> \_ -> Empty
        [first, .. as tail] ->
            \data ->
                when first data is
                    Done m -> Done m
                    Empty -> (choose tail) data
"#;
    let arm = |source: &str| {
        let run = resolve(&[("Case.roc", source)]);
        names(&run, "Case.roc", 9..=9)
    };
    assert_eq!(arm(code), "9: Case/choose().");
    for changed in [
        code.replace("\\choices ->", "\\choose ->"),
        code.replace("as tail", "as choose"),
        code.replace("\\data ->", "\\choose ->"),
        code.replace("(choose tail)", "(pass choose)"),
        code.replace("(choose tail)", "(Other.choose tail)"),
        code.replace("(choose tail)", "(choose as)"),
        code.replace(") data", ") then"),
    ] {
        assert!(arm(&changed).ends_with(" ?choose"), "{changed}");
    }
}

#[test]
fn legacy_guarded_recursion_keeps_the_local_and_the_call_before_a_grouped_argument() {
    let code = r#"interface Case exposes [step] imports []
step = \xs, ys ->
    next = List.first ys
    when xs is
        [] -> Yes
        [v, .. as tail] if Ok v == next || v == 0 -> step tail (List.dropFirst ys 1)
        _ -> No
"#;
    let reads = |source: &str| {
        let run = resolve(&[("Case.roc", source)]);
        names(&run, "Case.roc", 6..).matches(" 3:4").count()
    };
    assert_eq!(reads(&format!("{code}outside = next\nnext = No\n")), 1);
    assert_eq!(reads(&code.replace("as tail", "as next")), 0);
    assert_eq!(reads(&code.replace("== next", "== obj.next")), 0);
    assert_eq!(reads(&code.replace("== next", "== \"next\"")), 0);
    let recurses = |source: &str| {
        let run = resolve(&[("Case.roc", source)]);
        names(&run, "Case.roc", 6..=6).contains("Case/step().")
    };
    assert!(recurses(code));
    assert!(!recurses(&code.replace("as tail", "as step")));
    assert!(!recurses(&code.replace("step tail", "pass step")));
}

#[test]
fn split_lambda_parameters_reach_the_condition_guard_and_recursive_arguments() {
    let path = "Case.roc";
    let code = r#"interface Case exposes [seek] imports []
seek = \wanted, rest, data ->
    # accept wanted rest data
    if accepts rest data then
        Yes
    else
        when List.first data is
            # Ok wanted if wanted == rest ->
            Ok v if v == wanted || wanted == 0 ->
                seek wanted rest (List.dropFirst data 1)
            _ -> Bool.false

outside = |data| (wanted, rest, data)
wanted = 1
rest = 2
"#;
    let refs = |source: &str| {
        let run = resolve(&[(path, source)]);
        names(&run, path, 3..)
    };
    assert_eq!(
        refs(code),
        "4: 2:16 2:22\n7: ?List 2:22\n9: 2:8 2:8\n\
         10: Case/seek(). 2:8 2:16 ?List ?dropFirst 2:22\n\
         13: Case/wanted. Case/rest. 13:11"
    );
    for changed in [
        code.replace("Ok v if", "Ok wanted if"),
        code.replace("\\wanted, rest", "\\wanted, wanted"),
        code.replace("when List", "wanted = item\n        when List"),
        code.replace("seek wanted", "\\wanted -> seek wanted")
            .replace("v == wanted || wanted", "v == 1 || v"),
        code.replace("v == wanted || wanted", "v == rec.wanted || \"wanted\"")
            .replace("seek wanted", "seek Other.wanted"),
    ] {
        assert!(!refs(&changed).contains(" 2:8"), "{changed}");
    }
}

#[test]
fn legacy_parenthesized_calls_keep_the_recursive_callee_in_each_arm() {
    let path = "Traverse.roc";
    let code = r#"interface Traverse exposes [start] imports []
start = walk lcs x y i j
walk : Table, X, Y, U64, U64 -> Diff
walk = \lcs, x, y, i, j ->
    if i > 0 then
        Seq.push (walk lcs x y (i - 1) (j - 1)) { item: xi }
    else if j > 0 then
        Seq.push (walk lcs x y i (j - 1)) { item: xi }
    else if left < up then
        Seq.push (walk lcs x y (i - 1) j) { item: xi }
    else
        []
one = walk lcs x y (length x) (length y)
two = walk lcs x y i j
"#;
    let run = resolve(&[(path, code)]);
    let doc = &run.documents[path];
    let sites: Vec<_> = doc
        .occurrences
        .iter()
        .filter(|occ| doc.symbols[occ.symbol as usize].ends_with("/walk()."))
        .map(|occ| {
            (
                occ.place.start_line + 1,
                occ.place.start_column,
                occ.is_definition,
            )
        })
        .collect();
    assert_eq!(
        sites,
        [
            (2, 8, false),
            (3, 0, false),
            (4, 0, true),
            (6, 18, false),
            (8, 18, false),
            (10, 18, false),
            (13, 6, false),
            (14, 6, false),
        ]
    );

    // Preserve a real lexical parameter. A lost parameter, or two same-file
    // declarations, must instead leave the recovered occurrences open.
    let scoped = code.replace("\\lcs, x, y, i, j ->", "|walk, x, y, i, j|");
    let run = resolve(&[(path, &scoped)]);
    for line in [6, 8, 10] {
        assert!(names(&run, path, line..=line).contains(" 4:8"));
    }
    for changed in [
        code.replace("\\lcs", "\\walk"),
        format!("{code}walk = |s| s\n"),
    ] {
        let run = resolve(&[(path, &changed)]);
        for line in [6, 8, 10] {
            assert!(names(&run, path, line..=line).contains(" ?walk"));
        }
    }
    let shadow = code.replace("->\n    if", "->\n    walk = |s| s\n    if");
    let run = resolve(&[(path, &shadow)]);
    for line in [7, 9, 11] {
        assert!(names(&run, path, line..=line).contains(" ?walk"));
    }
    for other in ["item.walk", "Other.walk", "\"walk\"", "walk =", "walk,"] {
        let changed = code.replace("(walk lcs", &format!("({other} lcs"));
        let run = resolve(&[(path, &changed)]);
        assert!(!names(&run, path, 6..=10).contains("Traverse/walk"));
    }
}

#[test]
fn a_legacy_conditional_binding_keeps_the_following_record_in_scope() {
    let run = resolve(&[
        ("main.roc", "package [Client] {}\n"),
        (
            "Protocol/Frontend.roc",
            "module [parse]\nparse : { sql : Str, name : Str } -> Str\nparse = |args| args.sql\n",
        ),
        (
            "Client.roc",
            r#"module [init]
import Protocol.Frontend
init = |cmd, reuse|
    when cmd is
        Sql(sql) ->
            name =
                if reuse then
                    label(sql)
                else
                    ""
            {
                messages: sequence([
                    Protocol.Frontend.parse({ sql, name }),
                ]),
            }
        _ -> { messages: [] }
label = |s| s
sequence = |xs| xs
"#,
        ),
    ]);
    assert_eq!(
        names(&run, "Client.roc", 7..=8),
        "7: 3:13\n8: Client/label(). 5:12"
    );
    assert!(names(&run, "Client.roc", 12..=12).ends_with("Client/sequence()."));
    assert!(names(&run, "Client.roc", 13..=13).ends_with(
        "Protocol/Frontend/parse(). 5:12 Protocol/Frontend/parse().sql. \
         6:12 Protocol/Frontend/parse().name."
    ));
}

#[test]
fn record_arguments_link_the_parameter_field_and_the_captured_value() {
    let client = "Pg/Client.roc";
    let mut files = texts(&[
        ("main.roc", "package [Pg.Client, Pg.Cmd] {}\n"),
        (
            client,
            r#"module [prepare!]
import Cmd
import Pg.Cmd exposing [Cmd]
import Protocol.Frontend
Client := { stream : Str }
prepare! : Str, { name : Str, client : Client } => Cmd
prepare! = |sql, { name, client }|
    @Client({ stream }) = client
    messages = [
        Protocol.Frontend.parse({ sql, name }),
        Protocol.Frontend.describe({ name }),
    ]
    send!(stream, messages)?
    loop!(|msg, state|
        when msg is
            Params parameters -> next({ state & fields: parameters })
            Ready -> Cmd.prepared({ name, fields: state.fields }),
    )
outside = (name, messages)
name = "outer"
"#,
        ),
        (
            "Protocol/Frontend.roc",
            "module [parse, describe]\nparse : { sql : Str, name ?? Str } -> Str\nparse = |args| args.sql\ndescribe : { name ?? Str } -> Str\ndescribe = |args| args.name\n",
        ),
        (
            "Cmd.roc",
            "module [Cmd, prepared]\nCmd := []\nprepared : { name : Str, fields : Str } -> Cmd\nprepared = |args| @Cmd([])\n",
        ),
        (
            "Pg/Cmd.roc",
            "module [Cmd, prepared]\nimport Cmd\nCmd : Cmd.Cmd\nprepared : { name : Str } -> Str\nprepared = |args| args.name\n",
        ),
    ]);
    let first = run(&Roc, &files, None);
    assert_eq!(first.summary.unfinished, 0);
    assert_eq!(names(&first, client, 2..=2), "2: Cmd/Cmd#");
    assert!(names(&first, client, 6..=6).ends_with("Pg/Cmd/Cmd#"));
    assert_eq!(
        names(&first, client, 8..=13),
        "\
8: Pg/Client/Client# Pg/Client/Client#stream. 7:25
10: Protocol/Frontend/parse(). 7:12 Protocol/Frontend/parse().sql. 7:19 Protocol/Frontend/parse().name.
11: Protocol/Frontend/describe(). 7:19 Protocol/Frontend/describe().name.
13: 8:14 9:4"
    );
    assert!(
        names(&first, client, 17..=17)
            .contains(" Cmd/prepared(). 7:19 Cmd/prepared().name. Cmd/prepared().fields. 14:16")
    );
    assert_eq!(names(&first, client, 19..=19), "19: Pg/Client/name.");

    // The neighbor still exports `prepared`, but is not the imported `Cmd`.
    let hidden = files["Cmd.roc"].replace("Cmd, prepared", "Cmd");
    files.insert("Cmd.roc".to_owned(), hidden);
    let next = run(&Roc, &files, Some(&first));
    assert_eq!(next.documents, run(&Roc, &files, None).documents);
    let line = names(&next, client, 17..=17);
    assert!(line.contains("7:19") && !line.contains("/prepared()."));
}

#[test]
fn legacy_result_payloads_link_shorthand_values_to_the_correct_record() {
    let path = "Task.roc";
    let code = r#"module [finish, fail]
Output : { style : Str, id : U64 }
Problem : { style : Str, id : U64 }
finish : Output -> Result Output Problem
finish = |input|
    { style, id } = input
    check(id)?
    Ok({ style, id })
fail : Str, U64 -> Result Output Problem
fail = |style, id| Err({ style, id })
check : U64 -> Result {} Problem
check = |_| Ok({})
mapped : Result Problem Problem -> Result Output Problem
mapped = |input| Result.map_ok(input, |{ style, id }| { style, id })
read = |input|
    { style, id } = mapped(input)?
    Ok(style)
"#;
    let run = resolve(&[(path, code)]);
    assert_eq!(
        names(&run, path, 8..=8),
        "8: Task/Output#style. 6:6 Task/Output#id. 6:13"
    );
    assert_eq!(
        names(&run, path, 10..=10),
        "10: Task/Problem#style. 10:8 Task/Problem#id. 10:15"
    );
    assert_eq!(
        names(&run, path, 14..=14),
        "14: 14:10 Task/Problem#style. Task/Problem#id. Task/Output#style. 14:41 Task/Output#id. 14:48"
    );
    assert_eq!(
        names(&run, path, 16..=16),
        "16: Task/Output#style. Task/Output#id. Task/mapped(). 15:8"
    );

    let shadowed = format!("{code}Result(a, b) := [Other(a, b)]\n");
    let run = resolve(&[(path, &shadowed)]);
    assert_eq!(names(&run, path, 8..=8), "8: 6:6 6:13");
}

#[test]
fn only_a_single_unqualified_argument_can_be_a_record_shorthand() {
    let run = resolve(&[(
        "M.roc",
        r#"describe : { name : Str } -> Str
describe = |row| row.name
scalar : Str -> Str
scalar = |s| s
check = |name| (
    describe({ name }),
    scalar({ name }),
    describe({ name: name }),
    describe({ saved = name
        saved }),
    |name| describe({ name }),
    describe({ Labels.name }),
)
Labels := [].{ name = "label" }
forward = |row| (describe({ row }), row.name)
"#,
    )]);
    assert_eq!(
        names(&run, "M.roc", 6..),
        "\
6: M/describe(). M/describe().name. 5:9
7: M/scalar(). 5:9
8: M/describe(). M/describe().name. 5:9
9: M/describe(). 5:9
10: 9:15
11: M/describe(). M/describe().name. 11:5
12: M/describe(). M/Labels# M/Labels#name.
15: M/describe(). 15:11 15:11 M/describe().name."
    );
}

#[test]
fn then_can_start_an_indented_arm_or_name_a_function() {
    let run = resolve(&[(
        "M.roc",
        r#"then = |x| x
choose = |flag| if flag then
    value = then(1)
    value
else
    value = then(2)
    value
modern = |flag| if flag then(1) else 0
"#,
    )]);
    assert_eq!(
        names(&run, "M.roc", 2..),
        "2: 2:10\n3: M/then().\n4: 3:4\n6: M/then().\n7: 6:4\n8: 8:10 M/then()."
    );
}

#[test]
fn calls_around_a_nested_lambda_are_not_parameter_patterns() {
    let run = resolve(&[
        ("main.roc", "package [Frontend] {}\n"),
        ("Bytes/Encode.roc", "module [c_str]\nc_str = |s| [s]\n"),
        (
            "Frontend.roc",
            r#"module [bind]
import Bytes.Encode exposing [c_str]
bind : { portal ?? Str, name ?? Str, codes ?? List Str, values : List [Null, Value Str] } -> List (List Str)
bind = |{ portal ?? "", name ?? "", codes ?? [], values }|
    message('B', [
        c_str(portal),
        c_str(name),
        array(codes, identity),
        array(values, |value|
            when value is
                Null -> ""
                Value(b) -> b,
        ),
        array(codes, identity),
    ])
identity = |s| s
message = |_, parts| parts
array = |items, encode| List.map(items, encode)
"#,
        ),
    ]);
    assert_eq!(
        names(&run, "Frontend.roc", 6..=14),
        "\
6: Bytes/Encode/c_str(). 4:10
7: Bytes/Encode/c_str(). 4:24
8: Frontend/array(). 4:36 Frontend/identity().
9: Frontend/array(). 4:49
10: 9:23
11: Frontend/bind().Null.
12: Frontend/bind().Value. 12:22
14: Frontend/array(). 4:36 Frontend/identity()."
    );
}

#[test]
fn a_record_default_uses_names_without_declaring_them() {
    let code = "when = |x| x\n{ code ?? when(0) } = {}\nuse = |v| { v ?? code }\n";
    let run = resolve(&[("M.roc", code)]);
    assert_eq!(names(&run, "M.roc", 2..), "2: M/when().\n3: 3:7 M/code.");
}

/// Type paths prefer the module; expressions prefer the nearest type with that name.
#[test]
fn a_type_can_have_the_name_of_its_module() {
    let run = resolve(&[(
        "M.roc",
        r#"M := [].{
    M := [Third].{
        Deep : U8
        g : U8
        g = 1
    }
    Deep : Str
    g : Str
    g = ""
    f : M.Deep -> Str
    f = |r| r
    h : Str
    h = M.g
    k : M.M -> U64
    k = |r| match r {
        Third => 1
    }
    Inner := [].{
        M := [X].{
            Other : U8
        }
        p : M.Deep -> Str
        p = |r| r
        q : M
        q = M.X
    }
}
"#,
    )]);
    assert_eq!(
        names(&run, "M.roc", ..),
        "\
4: M/M#M#g.
8: M/M#g.
10: M/M#f(). M/M# M/M#Deep#
11: 11:9
12: M/M#h.
13: M/M# M/M#g.
14: M/M#k(). M/M# M/M#M#
15: 15:9
16: M/M#M#Third.
22: M/M#Inner#p(). M/M# M/M#Deep#
23: 23:13
24: M/M#Inner#q. M/M#Inner#M#
25: M/M#Inner#M# M/M#Inner#M#X."
    );
}

#[test]
fn a_file_sees_the_types_in_the_type_of_its_module() {
    let run = resolve(&[
        (
            "Wire.roc",
            r#"import Part exposing [Kept]

Wire := [].{
    Writer := List(U8).{
        start : {} -> Writer
        start = |{}| Writer.([])
    }
    Set := { size : U64 }.{}
    Both := { inside : U64 }.{}
    Part := { inside : U64 }.{}
    Kept := { inside : U64 }.{}
    Str : Str
}

Both := { outside : U64 }.{}

put : Writer, U8 -> Wire.Writer
put = |Writer.(list), byte| Writer.(list.append(byte))

set = Set.{ size: 1 }
both = Both.{ outside: 2 }
part = Part.{ outside: 3 }
kept = Kept.{ outside: 4 }

text : Str
text = "a"
"#,
        ),
        (
            "Part.roc",
            "Part := { outside : U64 }.{\n    Kept := { outside : U64 }.{}\n}\n",
        ),
    ]);
    assert_eq!(
        names(&run, "Wire.roc", ..),
        "\
1: Part/Part# Part/Part#Kept#
5: Wire/Wire#Writer#start(). Wire/Wire#Writer#
6: Wire/Wire#Writer#
17: Wire/put(). Wire/Wire#Writer# Wire/Wire# Wire/Wire#Writer#
18: Wire/Wire#Writer# Wire/Wire#Writer# 18:15 18:22
20: Wire/Wire#Set# Wire/Wire#Set#size.
21: Wire/Both# Wire/Both#outside.
22: Part/Part# Part/Part#outside.
23: Part/Part#Kept# Part/Part#Kept#outside.
25: Wire/text. Wire/Wire#Str#"
    );
}

#[test]
fn a_record_callback_takes_the_written_arguments_without_the_receiver() {
    let path = "Client.roc";
    let code = r#"module [run]
Input : { text : Str }
Output : { value : Str }
Parser : Input -> Output
Config := { parse : Parser }
run : Config -> Str
run = |@Config(cfg)| cfg.parse({ text: "hello" }).value
"#;
    let run = resolve(&[(path, code)]);
    assert_eq!(
        names(&run, path, 7..),
        "7: Client/Config# 7:15 Client/Config#parse. Client/Input#text. Client/Output#value."
    );
}

#[test]
fn an_inferred_callback_keeps_shorthand_fields_in_distinct_tag_payloads() {
    let path = "Panel.roc";
    let code = r#"module [make]
Input : { label : Str }
Event : [Mark { label : Str }, Note Str { label : Str }]
Panel := { send : Input -> Event }
make : Bool -> Panel
make = |flag|
    emit = |{ label }|
        if flag then Mark({ label }) else Note(label, { label })
    @Panel({ send: emit })
"#;
    let run = resolve(&[(path, code)]);
    assert_eq!(
        names(&run, path, 7..=8),
        "\
7: Panel/Input#label.
8: 6:8 Panel/Event#Mark. Panel/Event#label. 7:14 Panel/Event#Note. 7:14 Panel/Event#label[1]. 7:14"
    );
}

#[test]
fn methods_fields_and_tags_belong_to_the_type_of_the_value() {
    let run = resolve(&[(
        "main.roc",
        r#"app [main!] {}

Shape := [Circle(U64), Square({ side : U64 })].{
    area : Shape -> U64
    area = |shape| match shape {
        Circle(radius) => radius * 3
        Square({ side }) => side * side
    }
    grow : Shape, U64 -> Shape
    grow = |shape, by| match shape {
        Circle(radius) => Circle(radius + by)
        Square(square) => Square({ ..square, side: square.side + by })
    }
}

Room : { shapes : List(Shape), name : Str }
Page := { name : Str }.{
    area : Page -> U64
    area = |_| 0
}

total : Room, Page -> U64
total = |room, page| {
    areas = room.shapes.map(|shape| shape.grow(1).area())
    sum = room.shapes.fold(0, |all, shape| all + shape.area())
    named = room.name.count_utf8_bytes() + page.name.count_utf8_bytes()
    areas.len() + sum + named + page.area()
}

main! = |_| {
    room = { shapes: [Circle(1), Square({ side: 2 })], name: "a" }
    echo!(total(room, { name: "b" }).to_str())
    Ok({})
}

Frame : { size : { side : U64 } }

frame : U64 -> Frame
frame = |side| { size: { side } }
"#,
    )]);
    assert_eq!(
        names(&run, "main.roc", ..),
        "\
1: main/main!().
4: main/Shape#area(). main/Shape#
5: 5:12
6: main/Shape#Circle. 6:15
7: main/Shape#Square. main/Shape#side. 7:17 7:17
9: main/Shape#grow(). main/Shape# main/Shape#
10: 10:12
11: main/Shape#Circle. main/Shape#Circle. 11:15 10:19
12: main/Shape#Square. main/Shape#Square. 12:15 main/Shape#side. 12:15 main/Shape#side. 10:19
16: main/Shape#
18: main/Page#area(). main/Page#
22: main/total(). main/Room# main/Page#
24: 23:9 main/Room#shapes. 24:29 main/Shape#grow(). main/Shape#area().
25: 23:9 main/Room#shapes. 25:31 25:36 main/Shape#area().
26: 23:9 main/Room#name. 23:15 main/Page#name.
27: 24:4 25:4 26:4 23:15 main/Page#area().
31: main/Room#shapes. main/Shape#Circle. main/Shape#Square. main/Shape#side. main/Room#name.
32: main/total(). 31:4 main/Page#name.
38: main/frame(). main/Frame#
39: main/Frame#size. main/Frame#side. 39:9"
    );
}

#[test]
fn functions_without_annotations_get_their_types_from_their_uses() {
    let run = resolve(&[
        (
            "main.roc",
            r#"app [main!] {}

Cat := { name : Str }.{
    speak : Cat -> Str
    speak = |cat| cat.name
}
Dog := { name : Str }.{
    speak : Dog -> Str
    speak = |dog| dog.name
}
Book : { title : Str }
Film : { title : Str }

one = |animal| animal.speak()
both = |animal| animal.speak()
never = |animal| animal.speak()
title = |thing| thing.title
titles = |thing| thing.title

main! = |_| {
    book : Book
    book = { title: "c" }
    film : Film
    film = { title: "d" }
    echo!(one(Cat.{ name: "a" }))
    echo!(both(Cat.{ name: "a" }))
    echo!(both(Dog.{ name: "b" }))
    echo!(title(book))
    echo!(titles(book))
    echo!(titles(film))
    Ok({})
}
"#,
        ),
        (
            "Helper.roc",
            r#"Helper := [].{
    Fox := [Red].{
        bark : Fox -> Str
        bark = |_| ""
    }
    call = |animal| animal.bark()
    fox : Str
    fox = call(Fox.Red)
}
"#,
        ),
    ]);
    assert_eq!(
        names(&run, "main.roc", 14..=18),
        "\
14: 14:7 main/Cat#speak().
15: 15:8 ?speak
16: 16:9 ?speak
17: 17:9 main/Book#title.
18: 18:10 ?title"
    );
    // Other files can instantiate the function at different types.
    assert_eq!(
        names(&run, "Helper.roc", 6..),
        "\
6: 6:12 ?bark
7: Helper/Helper#fox.
8: Helper/Helper#call(). Helper/Helper#Fox# Helper/Helper#Fox#Red."
    );
}

#[test]
fn an_app_gets_types_from_its_platform() {
    let platform = r#"platform ""
    requires {
        [Model : model, Msg : msg] for program : {
            init : Str -> model,
            update : model, Event(msg) -> model,
        },
        step : Model, Msg -> Model,
        size : U64
    }
    exposes [Event]
    packages {}
    provides { "roc_run": run }

import Event

run : Str -> U64
run = |name| {
    model = (program.init)(name)
    _ = (program.update)(model, Event.quit(name))
    size
}

name : Str
name = "platform"
"#;
    let event = r#"Event(msg) := [Quit(Str), Sent(msg)].{
    quit : Str -> Event(msg)
    quit = |reason| Event.Quit(reason)
}
"#;
    let app = r#"app [Model, program, step, size] { pf: platform "../platform/main.roc" }

import pf.Event

Model : { count : U64, last : Str }

Command : [Add(U64)]

program = {
    init: |name| new(name),
    update: |model, event| match event {
        Quit(reason) => { ..model, last: reason }
        Sent(command) => step(model, command)
    },
}

new : Str -> Model
new = |name| { count: 0, last: name }

step = |model, command| match command {
    Add(count) => { ..model, count: model.count + count }
}

add : Command -> Model
add = |command| step(new(""), command)

size = 3

name = { count: 1 }
"#;
    let run = resolve(&[
        ("platform/main.roc", platform),
        ("platform/Event.roc", event),
        ("app/main.roc", app),
    ]);
    assert_eq!(
        names(&run, "app/main.roc", ..),
        "\
1: app/main/Model# app/main/program. app/main/step(). app/main/size.
3: app/main/pf/ platform/Event/Event#
10: platform/main/program.init. app/main/new(). 10:11
11: platform/main/program.update. 11:20
12: platform/Event/Event#Quit. 11:13 app/main/Model#last. 12:13
13: platform/Event/Event#Sent. app/main/step(). 11:13 13:13
17: app/main/new(). app/main/Model#
18: app/main/Model#count. app/main/Model#last. 18:7
20: 20:15
21: ?Add 20:8 app/main/Model#count. 20:8 app/main/Model#count. 21:8
24: app/main/add(). app/main/Command# app/main/Model#
25: app/main/step(). app/main/new(). 25:7
29: ?count"
    );
}

#[test]
fn a_type_without_a_name_is_found_out() {
    let run = resolve(&[(
        "Store.roc",
        r#"Store := { items : Dict(Str, Item) }.{
    Item : { price : U64 }

    filled : List(Str) -> Store
    filled = |names| {
        var $items = Dict.empty()
        for name in names {
            $items = $items.insert(name, { price: 1 })
        }
        { items: $items }
    }

    first : Store -> Try(Item, _)
    first = |store| store.items.get("a")

    price : Store -> U64
    price = |store| match first(store) {
        Ok(item) => item.price
        Err(_) => 0
    }

    pair : _one, _one -> (_one, _one)
    pair = |a, b| (a, b)
}
"#,
    )]);
    assert_eq!(
        names(&run, "Store.roc", ..),
        "\
1: Store/Store#Item#
4: Store/Store#filled(). Store/Store#
7: 5:14
8: 6:12 6:12 7:12 Store/Store#Item#price.
10: Store/Store#items. 6:12
13: Store/Store#first(). Store/Store# Store/Store#Item#
14: 14:13 Store/Store#items.
16: Store/Store#price(). Store/Store#
17: Store/Store#first(). 17:13
18: 18:11 Store/Store#Item#price.
22: Store/Store#pair().
23: 23:12 23:15"
    );
}

#[test]
fn a_legacy_record_builder_resolves_the_combiner_and_each_field_value() {
    let app = "examples/query.roc";
    let run = resolve(&[
        ("src/main.roc", "package [Pg.Cmd, Pg.Result] {}\n"),
        ("src/Pg/Cmd.roc", "module [u8]\nu8 = |n| n\n"),
        (
            "src/Pg/Result.roc",
            "module [combine, str, u8]\ncombine = |a, b, f| f(a, b)\nstr = |s| s\nu8 = |s| s\n",
        ),
        (
            app,
            r#"app [main!] { pg: "../src/main.roc" }
import pg.Pg.Cmd
import pg.Pg.Result
main! = |_|
    arg = Pg.Cmd.u8(32)
    arg |> expect_rows(
        { Pg.Result.combine <-
            name: Pg.Result.str("name"),
            age: Pg.Result.u8("age"),
        },
    )
expect_rows = |_, row| row
partial = |combine| { combine <-
    name: Pg.Result.str("name"),
    age: Pg.Result., u8(1),
}
"#,
        ),
    ]);
    assert!(names(&run, app, 5..=5).ends_with("src/Pg/Cmd/u8()."));
    assert!(names(&run, app, 7..=7).ends_with("src/Pg/Result/combine()."));
    assert!(names(&run, app, 8..=8).ends_with("src/Pg/Result/str()."));
    assert!(names(&run, app, 9..=9).ends_with("src/Pg/Result/u8()."));
    // A broken member access must not borrow the next identifier.
    assert_eq!(names(&run, app, 13..=13), "13: 13:11");
    assert!(names(&run, app, 14..=14).ends_with("src/Pg/Result/str()."));
    assert!(!names(&run, app, 15..=15).contains("/u8()."));
}

#[test]
fn a_triple_quoted_template_links_interpolations_but_not_generated_code() {
    let path = "Template.roc";
    let run = resolve(&[(
        path,
        r#"actual = "ok"
generate = """
    # Generated
    \"""
    escapeHtml : Str -> Str
    escapeHtml = \\input ->
        input |> Str.replaceEach "&" "&amp;"
    $(actual) ${actual} \$(ignored) \${ignored}
    """
escapeHtml = |input| input
ordinary = "${escapeHtml(generate)}"
"#,
    )]);
    assert!(
        !run.documents[path]
            .occurrences
            .iter()
            .any(|occurrence| (3..=7).contains(&(occurrence.place.start_line + 1)))
    );
    assert_eq!(
        names(&run, path, 8..=8),
        "8: Template/actual. Template/actual."
    );
    assert_eq!(
        names(&run, path, 11..),
        "11: Template/escapeHtml(). Template/generate."
    );
}

#[test]
fn an_interpolation_links_its_first_marker_to_the_expected_types_hook() {
    let run = resolve(&[
        (
            "Sqlite.roc",
            r#"Sqlite :: [].{
    Value : [Text(Str), Null]
    Query :: { sql : Str }.{
        from_quote = |sql| Ok(Query.{ sql })
        from_interpolation : List(Str) -> Try((Iter(Value) -> Query), [InvalidInterpolation(Str)])
        from_interpolation = |_| Ok(|_| Query.{ sql: "" })
        new : Str -> Query
        new = |sql| Query.{ sql }
    }
    Db := [].{
        execute! : Db, Query => {}
        execute! = |_, _| {}
    }
}
"#,
        ),
        (
            "main.roc",
            r#"import Sqlite
import Sqlite.Query
Other := [Other].{ from_interpolation = |_| Ok(|_| Other) }
run! : Sqlite.Db, Str => {}
run! = |db, name| {
    db.execute!("add ${Text(name)}, ${Null}")
    db.execute!("plain")
    db.execute!("escaped \${name}")
    db.execute!(Query.new("select ${name}"))
    prepared = "later ${Text("${name}")}"
    db.execute!(prepared)
}
other = |name| "${name}".Other
untyped = |name| "${name}"
"#,
        ),
    ]);
    assert_eq!(
        names(&run, "main.roc", 6..),
        "\
6: 5:8 Sqlite/Sqlite#Db#execute!(). Sqlite/Sqlite#Query#from_interpolation(). Sqlite/Sqlite#Value#Text. 5:12 Sqlite/Sqlite#Value#Null.
7: 5:8 Sqlite/Sqlite#Db#execute!().
8: 5:8 Sqlite/Sqlite#Db#execute!().
9: 5:8 Sqlite/Sqlite#Db#execute!(). Sqlite/Sqlite#Query# Sqlite/Sqlite#Query#new(). 5:12
10: Sqlite/Sqlite#Query#from_interpolation(). Sqlite/Sqlite#Value#Text. 5:12
11: 5:8 Sqlite/Sqlite#Db#execute!(). 10:4
13: main/Other#from_interpolation(). 13:9 main/Other#
14: 14:11"
    );
    let document = &run.documents["main.roc"];
    let calls = document.occurrences.iter().filter(|occurrence| {
        !occurrence.is_definition
            && document.symbols[occurrence.symbol as usize].ends_with("#from_interpolation().")
    });
    let spans: Vec<_> = calls
        .map(|call| {
            let place = call.place;
            (place.start_line + 1, place.start_column, place.end_column)
        })
        .collect();
    assert_eq!(spans, [(6, 21, 23), (10, 22, 24), (13, 16, 18)]);
}

#[test]
fn quoted_fields_link_only_to_their_expected_types_from_quote() {
    let bulk = r#"import RoutePath
import ElementId
BulkUpdate :: { path : RoutePath }.{
    Config : { activate_path : RoutePath, demo_id : ElementId, title : Str }
    default : BulkUpdate
    default = BulkUpdate.new({
        activate_path: "/activate",
        demo_id: "demo",
        title: "/activate",
    })
    new : Config -> BulkUpdate
    new = |config| BulkUpdate.{ path: config.activate_path }
}
later : RoutePath
later = {
    path = "/later"
    path
}
plain = "/activate"
interpolated = "${plain}".RoutePath
unknown : Missing
unknown = "/activate"
WrongInput := Str.{ from_quote : U8 -> Try(WrongInput, [BadQuotedBytes(Str)]) }
WrongOwner := Str.{ from_quote : Str -> Try(RoutePath, [BadQuotedBytes(Str)]) }
WrongError := Str.{ from_quote : Str -> Try(WrongError, [Other(Str)]) }
Duplicate := Str.{
    from_quote : Str -> Try(Duplicate, [BadQuotedBytes(Str)])
    from_quote : Str -> Try(Duplicate, [BadQuotedBytes(Str)])
}
bad = ("x".WrongInput, "x".WrongOwner, "x".WrongError, "x".Duplicate)
"#;
    let run = resolve(&[
        ("BulkUpdate.roc", bulk),
        (
            "RoutePath.roc",
            r#"RoutePath :: Str.{
    from_quote : Str -> Try(RoutePath, [BadQuotedBytes(Str)])
    from_quote = |value| Ok(RoutePath.(value))
    from_interpolation : List(Str) -> Try((Iter(Str) -> RoutePath), [InvalidInterpolation(Str)])
}
"#,
        ),
        (
            "ElementId.roc",
            r#"ElementId :: Str.{
    from_quote : Str -> Try(ElementId, [BadQuotedBytes(Str)])
    from_quote = |value| Ok(ElementId.(value))
}
"#,
        ),
    ]);
    let doc = &run.documents["BulkUpdate.roc"];
    let lines: Vec<_> = bulk.lines().collect();
    let quotes: Vec<_> = doc
        .occurrences
        .iter()
        .filter_map(|o| {
            let p = o.place;
            let line = lines[p.start_line as usize];
            let token = &line[p.start_column as usize..p.end_column as usize];
            let symbol = doc.symbols[o.symbol as usize].trim_start_matches("frigg roc . . ");
            (token == "\"").then_some((p.start_line + 1, p.start_column, symbol))
        })
        .collect();
    assert_eq!(
        quotes,
        [
            (7, 23, "RoutePath/RoutePath#from_quote()."),
            (8, 17, "ElementId/ElementId#from_quote()."),
            (16, 11, "RoutePath/RoutePath#from_quote()."),
        ]
    );
    assert_eq!(Roc.open_name("\""), "from_quote");
    assert!(names(&run, "BulkUpdate.roc", 20..=20).contains("#from_interpolation()."));
}

#[test]
fn builtin_str_inspect_distinguishes_direct_hooks_from_nested_dependencies() {
    let cmd = r#"Cmd := [].{
    Err := [TimedOut].{
        to_inspect : Err -> Str
        to_inspect = |_| ""
        to_str : Err -> Str
    }
    Output := { problem : Err }.{ to_inspect : Output -> Str }
}
expect {
    result : Try({}, [CmdErr(Cmd.Err)])
    result = Err(CmdErr(TimedOut))
    Str.inspect(result) == ""
}
show : Cmd.Err -> Str
show = |err| Str.inspect(err)
output : Cmd.Output -> Str
output = |val| Str.inspect(val)
plain : Cmd.Err -> Str
plain = |err| err.to_str()
nested : List({ errors : (Cmd.Err, Cmd.Err) }) -> Str
nested = |items| Str.inspect(items)
generic : Try({}, [Failed(a)]) -> Str
generic = |result| Str.inspect(result)
"#;
    let run = resolve(&[
        ("Cmd.roc", cmd),
        (
            "Duration.roc",
            r#"Duration :: { nanos : U64 }.{
    zero : Duration
    zero = Duration.{ nanos: 0 }
    millis : U64 -> Duration
    millis = |n| Duration.{ nanos: n }
    to_str : Duration -> Str
    to_str = |_| ""
    to_inspect : Duration -> Str
    to_inspect = |d| d.to_str()
}
expect Duration.millis(1500).to_inspect() == ""
expect Str.inspect(Duration.millis(1500)) == ""
expect Str.inspect(Duration.zero) == ""
expect Str.inspect(Duration.zero.to_str()) == ""
expect Str.inspect(TooSlow(Duration.zero)) == ""
expect Str.inspect({ timeout: Duration.zero }) == ""
timeout = Duration.zero
expect Str.inspect({ timeout }) == ""
unknown = |d| Str.inspect(d)
inspect = |_| ""
expect inspect(Duration.zero) == ""
expect Str.inspect(Other.{ n: 0 }) == ""
Other :: { n : U64 }.{
    to_inspect : Duration -> Str
    to_inspect = |_| ""
}
wrong : Try({}, [TooSlow(Other)]) -> Str
wrong = |result| Str.inspect(result)
callback : { run : Duration -> Str } -> Str
callback = |item| Str.inspect(item)
"#,
        ),
        (
            "Shadow.roc",
            r#"import Duration
Str :: [].{ inspect = |_| "" }
expect Str.inspect(Duration.zero) == ""
show : Try({}, [TooSlow(Duration)]) -> Str
show = |result| Str.inspect(result)
"#,
        ),
        (
            "Wrapper.roc",
            r#"import Duration
Try(ok, err) := [Hidden]
show : Try({}, [TooSlow(Duration)]) -> Str
show = |result| Str.inspect(result)
"#,
        ),
    ]);
    let doc = &run.documents["Cmd.roc"];
    let lines: Vec<_> = cmd.lines().collect();
    let hooks: Vec<_> = doc
        .occurrences
        .iter()
        .filter(|o| !o.is_definition && o.place.start_line >= 8)
        .filter_map(|o| {
            let symbol = &doc.symbols[o.symbol as usize];
            let hook = symbol.split_once("Cmd#")?.1.strip_suffix("().")?;
            let p = o.place;
            let line = lines[p.start_line as usize];
            let token = &line[p.start_column as usize..p.end_column as usize];
            Some((p.start_line + 1, token, hook))
        })
        .collect();
    assert_eq!(
        hooks,
        [
            (12, ")", "Err#to_inspect"),
            (15, "(", "Err#to_inspect"),
            (17, "(", "Output#to_inspect"),
            (19, "to_str", "Err#to_str"),
            (21, ")", "Err#to_inspect"),
        ]
    );
    assert_eq!(
        names(&run, "Cmd.roc", 12..=12),
        "12: 11:4 Cmd/Cmd#Err#to_inspect()."
    );
    assert!(names(&run, "Cmd.roc", 23..).contains("?to_inspect"));
    assert_eq!(
        names(&run, "Duration.roc", 11..=14),
        "\
11: Duration/Duration# Duration/Duration#millis(). Duration/Duration#to_inspect().
12: Duration/Duration#to_inspect(). Duration/Duration# Duration/Duration#millis().
13: Duration/Duration#to_inspect(). Duration/Duration# Duration/Duration#zero.
14: Duration/Duration# Duration/Duration#zero. Duration/Duration#to_str()."
    );
    for controls in [
        names(&run, "Duration.roc", 15..=22),
        names(&run, "Duration.roc", 27..),
        names(&run, "Shadow.roc", 5..),
        names(&run, "Wrapper.roc", 4..),
    ] {
        assert!(!controls.contains("to_inspect"), "{controls}");
    }
    assert_eq!(
        names(&run, "Shadow.roc", 3..=3),
        "3: Shadow/Str# Shadow/Str#inspect(). Duration/Duration# Duration/Duration#zero."
    );
    let document = &run.documents["Duration.roc"];
    let spans: Vec<_> = document
        .occurrences
        .iter()
        .filter(|occurrence| occurrence.place.start_line == 11)
        .map(|occurrence| (occurrence.place.start_column, occurrence.place.end_column))
        .collect();
    assert_eq!(spans, [(7, 10), (11, 18), (18, 19), (19, 27), (28, 34)]);
}

#[test]
fn builtin_json_dispatches_on_the_encoded_value_or_the_parsed_success_type() {
    let run = resolve(&[
        (
            "Url.roc",
            r#"Url :: { raw : Str }.{
    parse : Str -> Try(Url, [Invalid])
    to_str : Url -> Str
    to_inspect : Url -> Str
    to_inspect = |url| "Url(${Json.to_str(to_str(url))})"
    encoder_for : encoding -> (Url, state -> Try(state, err))
    parser_for : encoding -> (state -> Try({ value : Url, rest : state }, err))
}
"#,
        ),
        (
            "main.roc",
            r#"import Url
url : Url
url = "https://example.com"
encoded = Json.to_str(url)
decoded : Try(Url, [InvalidJson(Str)])
decoded = Json.parse(encoded)
expect {
    result : Try(Url, [InvalidJson(Str)])
    result = Json.parse("bad")
    result == Err(Json.invalid_json({}))
}
shown = Str.inspect(url)
direct = Url.parse(encoded)
text = Json.to_str(Url.to_str(url))
record = Json.to_str({ url })
unknown = Json.parse(encoded)
other : Try(Str, [InvalidJson(Str)])
other = Json.parse(encoded)
Wrong := Str.{
    encoder_for : encoding -> (Url, state -> Try(state, err))
    parser_for : encoding -> (state -> Try({ value : Url, rest : state }, err))
}
bad = Json.to_str(Wrong.(""))
wrong : Try(Wrong, [InvalidJson(Str)])
wrong = Json.parse(encoded)
"#,
        ),
        (
            "Shadow.roc",
            r#"import Url
Json := [].{
    to_str : Url -> Str
    parse : Str -> Try(Url, [InvalidJson(Str)])
}
round_trip : Try(Url, [InvalidJson(Str)])
round_trip = Json.parse(Json.to_str(url))
url : Url
url = ""
"#,
        ),
    ]);
    let doc = &run.documents["main.roc"];
    let hooks: Vec<_> = doc
        .occurrences
        .iter()
        .filter(|occurrence| !occurrence.is_definition)
        .filter_map(|occurrence| {
            let symbol = &doc.symbols[occurrence.symbol as usize];
            let method = symbol.split_once('#')?.1.strip_suffix("().")?;
            let p = occurrence.place;
            Some((p.start_line + 1, p.start_column, p.end_column, method))
        })
        .collect();
    assert_eq!(
        hooks,
        [
            (4, 21, 22, "encoder_for"),
            (6, 20, 21, "parser_for"),
            (9, 23, 24, "parser_for"),
            (12, 19, 20, "to_inspect"),
            (13, 13, 18, "parse"),
            (14, 23, 29, "to_str"),
        ]
    );
    assert!(!names(&run, "Url.roc", 5..=5).contains("encoder_for"));
    assert_eq!(
        names(&run, "Shadow.roc", 7..=7),
        "7: Shadow/Json# Shadow/Json#parse(). Shadow/Json# Shadow/Json#to_str(). Shadow/url."
    );
}

#[test]
fn derived_json_codecs_are_owner_specific_dependencies_not_factory_calls() {
    let path = r#"import OsStr
Path :: [Utf8(Str)].{
    utf8 : Str -> Path
    parser_for : _
    encoder_for : _
    show : Str -> Str
    show = |raw| "Path(${Json.to_str(raw)})"
}
expect {
    original = Path.utf8("p")
    decoded : Try(Path, _)
    decoded = Json.parse(Json.to_str(original))
    decoded == Ok(original)
}
expect Json.to_str(Path.utf8("a")) == Json.to_str(OsStr.utf8("a"))
result : Try(OsStr, _)
result = Json.parse(Json.to_str(Path.utf8("b")))
unknown = Json.parse(Json.to_str(OsStr.utf8("c")))
generic = |value| Json.to_str(value)
"#;
    let run = resolve(&[
        ("Path.roc", path),
        (
            "OsStr.roc",
            r#"OsStr := Str.{
    utf8 : Str -> OsStr
    parser_for : _
    encoder_for : _
}
"#,
        ),
        (
            "Custom.roc",
            r#"Custom := Str.{
    encoder_for : _
    encoder_for = |encoding| encoding
    parser_for : _
    parser_for = |encoding| encoding
}
encoded = Json.to_str(Custom.("x"))
parsed : Try(Custom, _)
parsed = Json.parse(encoded)
Duplicate := Str.{
    encoder_for : _
    encoder_for : _
}
ambiguous = Json.to_str(Duplicate.("x"))
"#,
        ),
    ]);
    let doc = &run.documents["Path.roc"];
    let lines: Vec<_> = path.lines().collect();
    let hooks: Vec<_> = doc
        .occurrences
        .iter()
        .filter(|occurrence| !occurrence.is_definition)
        .filter_map(|occurrence| {
            let symbol = &doc.symbols[occurrence.symbol as usize];
            let hook = symbol.rsplit_once('/')?.1.strip_suffix("().")?;
            let p = occurrence.place;
            let line = lines[p.start_line as usize];
            let token = &line[p.start_column as usize..p.end_column as usize];
            (hook.ends_with("#encoder_for") || hook.ends_with("#parser_for")).then_some((
                p.start_line + 1,
                p.start_column,
                token,
                hook,
            ))
        })
        .collect();
    assert_eq!(
        hooks,
        [
            (12, 45, ")", "Path#encoder_for"),
            (12, 46, ")", "Path#parser_for"),
            (15, 33, ")", "Path#encoder_for"),
            (15, 65, ")", "OsStr#encoder_for"),
            (17, 46, ")", "Path#encoder_for"),
            (17, 47, ")", "OsStr#parser_for"),
            (18, 48, ")", "OsStr#encoder_for"),
        ]
    );
    assert!(!names(&run, "Path.roc", 7..=7).contains("encoder_for"));
    assert!(names(&run, "Path.roc", 18..=18).contains("?parser_for"));
    assert!(names(&run, "Path.roc", 19..).contains("?encoder_for"));
    assert!(!names(&run, "Custom.roc", 7..=9).contains("_for"));
    assert!(names(&run, "Custom.roc", 14..).contains("?encoder_for"));
}

#[test]
fn builtin_list_sorts_compare_the_item_or_the_projected_key() {
    let run = resolve(&[
        (
            "Utc.roc",
            r#"Utc := { nanos : I128 }.{
    order_relative_to : Utc, Utc -> [Before, Same, After]
    order_relative_to = |a, b| a.nanos.order_relative_to(b.nanos)
}
epoch : Utc
epoch = Utc.{ nanos: 0 }
times = [epoch, epoch]
files = [{ modified: epoch, name: "old" }]
sorted = List.sort([epoch, epoch])
names = List.sort_by(files, |file| file.modified).map(|file| file.name)
reverse = times.sort_reversed()
latest = files.sort_by_reversed(|file| file.modified)
numbers = List.sort([epoch.nanos])
primitive = List.sort_by(times, |time| time.nanos)
explicit = List.sort_with(times, |_, _| Same)
unknown = |items| List.sort(items)
Wrong := I128.{ order_relative_to : Wrong, Wrong -> [Before, Same, Later] }
bad = List.sort([Wrong.(0)])
"#,
        ),
        (
            "Shadow.roc",
            r#"import Utc
List := [].{ sort = |items| items }
sorted = List.sort([Utc.{ nanos: 0 }])
"#,
        ),
    ]);
    let document = &run.documents["Utc.roc"];
    let spans: Vec<_> = document
        .occurrences
        .iter()
        .filter(|occurrence| {
            !occurrence.is_definition
                && document.symbols[occurrence.symbol as usize].ends_with("#order_relative_to().")
        })
        .map(|occurrence| {
            let p = occurrence.place;
            (p.start_line + 1, p.start_column, p.end_column)
        })
        .collect();
    assert_eq!(
        spans,
        [
            (2, 4, 21), // The annotation still refers to the definition.
            (9, 18, 19),
            (10, 20, 21),
            (11, 29, 30),
            (12, 31, 32),
        ]
    );
    assert!(document.occurrences.iter().any(|occurrence| {
        let p = occurrence.place;
        (p.start_line + 1, p.start_column, p.end_column) == (9, 14, 18)
            && document.symbols[occurrence.symbol as usize].starts_with(OUTSIDE_PREFIX)
    }));
    assert_eq!(
        names(&run, "Shadow.roc", 3..),
        "3: Shadow/List# Shadow/List#sort(). Utc/Utc# Utc/Utc#nanos."
    );
}

#[test]
fn collection_key_hashes_are_dependencies_not_calls_or_argument_links() {
    let main = r#"import Key
expect
    match (Key.parse("A"), Key.parse("a")) {
        (Ok(stored), Ok(lookup)) => Dict.single(stored, "ok").get(lookup) == Ok("ok")
        _ => False
    }
key : Key
key = Key.make("a")
expect Dict.single(Key.make("a"), 1).get(Key.make("A")) == Ok(1)
expect Dict.from_list([(Key.make("a"), 1), (key, 2)]).get(key) == Ok(2)
expect Set.from_list([Key.make("a"), key]).contains(key)
expect Set.from_list([key, key]).len() == 1
expect Dict.from_list([(key, 1)]).len() == 1
read : Dict(Key, Str), Key -> Try(Str, [KeyNotFound])
read = |dict, item| Dict.get(dict, item)
explicit = |state| Key.to_hash(key, state)
expect [key].contains(key)
expect List.contains([key], key)
expect Dict.single("name", key).get("name") == Ok(key)
expect Dict.from_list([("name", key)]).len() == 1
expect Key.parse("a") == Ok(key)
unknown = |item| Set.single(item)
"#;
    let run = resolve(&[
        (
            "Key.roc",
            r#"Key :: { raw : Str }.{
    make : Str -> Key
    parse : Str -> Try(Key, [Invalid])
    is_eq : Key, Key -> Bool
    to_hash : Key, Hasher -> Hasher
    to_hash = |key, state| Str.to_hash(key.raw, state)
}
"#,
        ),
        ("main.roc", main),
    ]);
    let doc = &run.documents["main.roc"];
    let lines: Vec<_> = main.lines().collect();
    let hashes: Vec<_> = doc
        .occurrences
        .iter()
        .filter(|occurrence| doc.symbols[occurrence.symbol as usize].ends_with("Key#to_hash()."))
        .map(|occurrence| {
            let p = occurrence.place;
            let line = lines[p.start_line as usize];
            let token = &line[p.start_column as usize..p.end_column as usize];
            (p.start_line + 1, p.start_column, token)
        })
        .collect();
    assert_eq!(
        hashes,
        [
            (4, 60, ")"),
            (4, 72, ")"),
            (9, 35, ")"),
            (9, 54, ")"),
            (10, 52, ")"),
            (10, 61, ")"),
            (11, 41, ")"),
            (11, 55, ")"),
            (12, 31, ")"),
            (13, 32, ")"),
            (15, 39, ")"),
            (16, 23, "to_hash"),
        ]
    );
    assert_eq!(
        names(&run, "main.roc", 4..=4),
        "4: 4:12 Key/Key#to_hash(). 4:24 Key/Key#to_hash()."
    );
    assert!(!names(&run, "main.roc", 17..=21).contains("to_hash"));
    assert!(names(&run, "main.roc", 22..).contains("?to_hash"));
    assert!(names(&run, "Key.roc", 5..=5).contains("Key/Key#to_hash()."));
}

#[test]
fn key_hashes_require_the_real_collection_and_owner_hasher_signature() {
    let run = resolve(&[
        (
            "Shadow.roc",
            r#"Key := Str.{ to_hash : Key, Hasher -> Hasher }
Dict := [].{
    single : Key, Str -> Dict
    get : Dict, Key -> Str
}
Set := [].{
    from_list : List(Key) -> Set
    contains : Set, Key -> Bool
}
key = Key.("x")
value = Dict.single(key, "x").get(key)
expect Set.from_list([key]).contains(key)
"#,
        ),
        (
            "Wrong.roc",
            r#"Other := U64
Wrong := U64.{ to_hash : Other, Hasher -> Hasher }
Short := U64.{ to_hash : Short -> Hasher }
Result := U64.{ to_hash : Result, Hasher -> Str }
one = Dict.single(Wrong.(1), "x")
two = Set.single(Short.(1))
three = Set.from_list([Result.(1)])
"#,
        ),
        (
            "Fake.roc",
            r#"Hasher := U64
Fake := Str.{ to_hash : Fake, Hasher -> Hasher }
dict = Dict.single(Fake.("x"), 1)
"#,
        ),
    ]);
    for (path, start) in [("Shadow.roc", 11), ("Wrong.roc", 5), ("Fake.roc", 3)] {
        let controls = names(&run, path, start..);
        assert!(!controls.contains("to_hash"), "{controls}");
    }
    assert!(names(&run, "Shadow.roc", 11..).contains("Shadow/Dict#get()."));
    assert!(names(&run, "Shadow.roc", 12..).contains("Shadow/Set#contains()."));
}

#[test]
fn equality_operators_link_the_compared_type_not_its_contents() {
    let run = resolve(&[
        (
            "OsStr.roc",
            r#"OsStr := { raw : Str }.{
    utf8 : Str -> OsStr
    utf8 = |raw| OsStr.{ raw }
    unix : Str -> OsStr
    unix = utf8
    is_eq : OsStr, OsStr -> Bool
    is_eq = |a, b| a.raw == b.raw
}
"#,
        ),
        (
            "main.roc",
            r#"import OsStr
expect OsStr.utf8("abc") == OsStr.unix("abc")
expect OsStr.unix("abc") != OsStr.utf8("def")
expect {
    value : OsStr
    value = "abc"
    value == OsStr.utf8("abc") and value == OsStr.unix("abc")
}
compare : OsStr, OsStr -> Bool
compare = |a, b| a == b and Str.inspect(a) != Str.inspect(b)
expect Dict.single(OsStr.unix("a"), 1).get(OsStr.utf8("a")) == Ok(1)
expect [OsStr.utf8("a")] != [OsStr.unix("b")]
unknown = |a, b| a == b
later = |a, b| {
    same = a == b
    same and a != OsStr.utf8("abc")
}
"#,
        ),
    ]);
    assert_eq!(
        names(&run, "main.roc", 2..=2),
        "2: OsStr/OsStr# OsStr/OsStr#utf8(). OsStr/OsStr#is_eq(). OsStr/OsStr# OsStr/OsStr#unix()."
    );
    assert!(!names(&run, "OsStr.roc", 7..).contains("is_eq"));
    let document = &run.documents["main.roc"];
    let spans: Vec<_> = document
        .occurrences
        .iter()
        .filter(|occurrence| {
            document.symbols[occurrence.symbol as usize].ends_with("OsStr#is_eq().")
        })
        .map(|occurrence| {
            let place = occurrence.place;
            (place.start_line + 1, place.start_column, place.end_column)
        })
        .collect();
    assert_eq!(
        spans,
        [
            (2, 25, 27),
            (3, 25, 27),
            (7, 10, 12),
            (7, 41, 43),
            (10, 19, 21),
            (15, 13, 15),
            (16, 15, 17),
        ]
    );
}

#[test]
fn equality_requires_one_method_with_both_parameters_on_the_same_owner() {
    let run = resolve(&[(
        "Owners.roc",
        r#"One := U64.{ is_eq : _ }
Two := U64.{ is_eq : _ }
Wrong := U64.{ is_eq : One, Wrong -> Bool }
Mixed := U64.{ is_eq : Mixed, Two -> Bool }
Short := U64.{ is_eq : Short -> Bool }
Result := U64.{ is_eq : Result, Result -> Str }
Duplicate := U64.{
    is_eq : Duplicate, Duplicate -> Bool
    is_eq : Duplicate, Duplicate -> Bool
}
expect One.(1) == One.(2) or Two.(1) != Two.(2)
expect One.(1) == Two.(1)
expect Two.(1) != One.(1)
expect Wrong.(1) == Wrong.(2)
expect Mixed.(1) != Mixed.(2)
expect Short.(1) == Short.(2)
expect Result.(1) != Result.(2)
expect Duplicate.(1) == Duplicate.(2)
expect One.(1) < One.(2) and Two.(2) >= Two.(1)
expect One.(1) == One.(2) == One.(3)
"#,
    )]);
    assert_eq!(
        names(&run, "Owners.roc", 11..=11),
        "11: Owners/One# Owners/One#is_eq(). Owners/One# Owners/Two# Owners/Two#is_eq(). Owners/Two#"
    );
    let controls = names(&run, "Owners.roc", 12..);
    assert!(!controls.contains("is_eq"), "{controls}");
}

#[test]
fn ordering_and_arithmetic_link_the_typed_infix_tokens() {
    let main = r#"import Duration
Timer := [].{ elapsed! : Timer => Duration }
early! : Timer => Bool
early! = |start| start.elapsed!() < Duration.millis(500)
expect !(Duration.millis(2) <= Duration.zero)
expect Duration.millis(1) > Duration.zero and Duration.zero >= Duration.zero
expect Duration.millis(2) - Duration.millis(1) == Duration.millis(1)
expect {
    budget = Duration.millis(5)
    spent = Duration.millis(7)
    left = budget - spent
    left == Duration.zero and (budget - Duration.millis(2)) == Duration.millis(3)
}
later = |a, b| {
    total = a + b - a
    total < Duration.millis(5)
}
"#;
    let run = resolve(&[
        (
            "Duration.roc",
            r#"Duration :: { nanos : U64 }.{
    zero : Duration
    millis : U64 -> Duration
    is_eq : _
    is_lt : Duration, Duration -> Bool
    is_lt = |a, b| a.nanos < b.nanos
    is_lte : Duration, Duration -> Bool
    is_gt : Duration, Duration -> Bool
    is_gte : Duration, Duration -> Bool
    plus : Duration, Duration -> Duration
    minus : Duration, Duration -> Duration
}
expect Duration.zero < Duration.millis(1)
"#,
        ),
        ("main.roc", main),
    ]);
    assert!(!names(&run, "Duration.roc", 6..=6).contains("is_lt"));
    assert!(names(&run, "Duration.roc", 13..).contains("Duration/Duration#is_lt()."));
    let document = &run.documents["main.roc"];
    let lines: Vec<_> = main.lines().collect();
    let calls: Vec<_> = document
        .occurrences
        .iter()
        .filter_map(|occurrence| {
            let symbol = &document.symbols[occurrence.symbol as usize];
            let method = symbol
                .split_once("Duration/Duration#")?
                .1
                .strip_suffix("().")?;
            let p = occurrence.place;
            let line = lines[p.start_line as usize];
            let token = &line[p.start_column as usize..p.end_column as usize];
            (method != "millis").then_some((p.start_line + 1, token, method))
        })
        .collect();
    assert_eq!(
        calls,
        [
            (4, "<", "is_lt"),
            (5, "<=", "is_lte"),
            (6, ">", "is_gt"),
            (6, ">=", "is_gte"),
            (7, "-", "minus"),
            (7, "==", "is_eq"),
            (11, "-", "minus"),
            (12, "==", "is_eq"),
            (12, "-", "minus"),
            (12, "==", "is_eq"),
            (15, "+", "plus"),
            (15, "-", "minus"),
            (16, "<", "is_lt"),
        ]
    );
    for (_, token, method) in calls {
        assert_eq!(Roc.open_name(token), method);
    }
}

#[test]
fn ordering_and_arithmetic_do_not_guess_an_operator_or_owner() {
    let run = resolve(&[(
        "Owners.roc",
        r#"One := U64.{
    is_lt : One, One -> Bool
    is_lte : One, One -> One
    is_gt : One, Two -> Bool
    is_gte : One -> Bool
    plus : One, One -> One
    minus : One, One -> One
    times : One, One -> One
}
Two := U64.{
    plus : Two, Two -> Bool
    minus : One, Two -> Two
}
Duplicate := U64.{
    minus : Duplicate, Duplicate -> Duplicate
    minus : Duplicate, Duplicate -> Duplicate
}
expect One.(1) < Two.(2)
expect One.(1) <= One.(2) or One.(2) > One.(1) or One.(1) >= One.(1)
mixed = (One.(1) + Two.(2), Two.(1) - One.(2))
wrong = (Two.(1) + Two.(2), Two.(1) - Two.(2))
duplicate = Duplicate.(1) - Duplicate.(1)
other = (-One.(1), One.(1) * One.(2), One.(1) ..< One.(2))
unknown = |a, b| (a < b, a + b, b - a)
missing = (absent < One.(2), One.(1) + absent)
conflict = One.(1) + Two.(2) - One.(3) < One.(4)
expect One.(1) < One.(2) < One.(3)
broken = One.(1) + + One.(2)
"#,
    )]);
    let controls = names(&run, "Owners.roc", 18..);
    assert!(!controls.contains("()."), "{controls}");
}

#[test]
fn a_record_builder_links_its_dot_to_the_owners_map2() {
    let run = resolve(&[
        (
            "Sqlite.roc",
            "Sqlite := [].{\n    Decoder := [].{ map2 = |a, b, f| f(a, b) }\n}\n",
        ),
        (
            "Other.roc",
            "Other := [].{\n    Decoder := [].{ map2 = |a, b, f| f(a, b) }\n}\n",
        ),
        (
            "main.roc",
            r#"import Sqlite.Decoder
import Other
pair = |a, b| { a, b }.Decoder
also = |a, b| { a, b }.Other.Decoder
one = |a| { x: a }.Decoder
legacy = |f, a, b| { f <- x: a, y: b }
"#,
        ),
    ]);
    assert_eq!(
        names(&run, "main.roc", 3..),
        "\
3: 3:8 3:11 Sqlite/Sqlite#Decoder#map2(). Sqlite/Sqlite#Decoder#
4: 4:8 4:11 Other/Other#Decoder#map2(). Other/Other# Other/Other#Decoder#
5: 5:7 Sqlite/Sqlite#Decoder#
6: 6:10 6:13 6:16"
    );
    let document = &run.documents["main.roc"];
    let calls = document
        .occurrences
        .iter()
        .filter(|occurrence| document.symbols[occurrence.symbol as usize].ends_with("#map2()."));
    let spans: Vec<_> = calls
        .map(|call| (call.place.start_column, call.place.end_column))
        .collect();
    assert_eq!(spans, [(22, 23), (22, 23)]);
}

#[test]
fn a_record_builder_makes_a_record_of_what_is_in_the_values() {
    let run = resolve(&[(
        "Builder.roc",
        r#"Builder(a) := { value : a }.{
    pure : a -> Builder(a)
    pure = |x| { value: x }

    map2 : Builder(a), Builder(b), (a, b -> c) -> Builder(c)
    map2 = |a, b, combine| { value: combine(a.value, b.value) }

    run : Builder(a) -> a
    run = |builder| builder.value
}

Point := { x : U64 }.{
    twice : Point -> Point
    twice = |point| { x: point.x * 2 }
}

Built : { count : U64, point : Point, name : Str }

make : U64 -> Built
make = |count| {
    built = {
        count: Builder.pure(count),
        point: Builder.pure(Point.{ x: 1 }),
        name: Builder.pure("Roc"),
    }.Builder
    _ = built.run().point.twice()
    built.run()
}
"#,
    )]);
    assert_eq!(
        names(&run, "Builder.roc", 19..),
        "\
19: Builder/make(). Builder/Built#
22: Builder/Built#count. Builder/Builder# Builder/Builder#pure(). 20:8
23: Builder/Built#point. Builder/Builder# Builder/Builder#pure(). Builder/Point# Builder/Point#x.
24: Builder/Built#name. Builder/Builder# Builder/Builder#pure().
25: Builder/Builder#map2(). Builder/Builder#
26: 21:4 Builder/Builder#run(). Builder/Built#point. Builder/Point#twice().
27: 21:4 Builder/Builder#run()."
    );
}

#[test]
fn names_are_visible_where_roc_sees_them() {
    let run = resolve(&[(
        "main.roc",
        r#"app [main!] {}

count = 1.U64

Config := [].{
    depth : U64 -> U64
    depth = |n| if n == 0 { 0 } else { depth(n - 1) }
    count : U64
    count = count + 1
    twice : U64
    twice = count * 2
}

pick : Try(U64, [Low(U64), High(U64)]) -> U64
pick = |result| match result {
    Ok(n) => n
    Err(Low(n)) | Err(High(n)) => n
}

label : Str -> Str
label = |path| match path {
    "notes/${name}.txt" => name
    _ => path
}

sum : List(U64) -> U64
sum = |items| {
    var $all = count
    for item in items {
        $all = $all + item
    }
    $all
}

read : Str -> Try(U64, [Bad(Str), Other])
read = |text| {
    n = U64.from_str(text) ? |_| Bad(text)
    m = U64.from_str(text) ? |_| Other
    Ok(n + m)
}

show : a -> Str where [a.label : a -> Str]
show = |item| item.label()

make : {} -> thing where [thing.start : {} -> thing]
make = |_| {
    Thing : thing
    Thing.start({})
}

main! = |_| Ok({})
"#,
    )]);
    assert_eq!(
        names(&run, "main.roc", 5..=47),
        "\
6: main/Config#depth().
7: 7:13 main/Config#depth(). 7:13
8: main/Config#count.
9: main/count.
10: main/Config#twice.
11: main/Config#count.
14: main/pick().
15: 15:8
16: 16:7
17: main/pick().Low. main/pick().High. 17:12 17:12
20: main/label().
21: 21:9
22: 22:13
23: 21:9
26: main/sum().
28: main/count.
29: 27:7
30: 28:8 28:8 29:8
32: 28:8
35: main/read().
37: 36:8 main/read().Bad. 36:8
38: 36:8 main/read().Other.
39: 37:4 38:4
42: main/show(). 42:7 42:7
43: 43:8 main/show().label().
45: main/make(). 45:13 45:13
47: 45:13"
    );
    assert_eq!(
        names(&run, "main.roc", 48..=48),
        "48: 47:4 main/make().start()."
    );
}

#[test]
fn the_members_of_a_local_type_see_each_other() {
    let run = resolve(&[(
        "Local.roc",
        r#"Local := U8.{}

next : Str -> Str
next = |text| text

run : U8 -> U64
run = |start| {
    Counter := U8.{
        first : Counter -> U64
        first = |counter| next(counter) + counter.next()
        next : Counter -> U64
        next = |_| 1
    }
    counter : Counter
    counter = Counter.(start)
    Counter.first(counter) + counter.next()
}
"#,
    )]);
    assert_eq!(
        names(&run, "Local.roc", 9..),
        "\
9: 10:8 8:4
10: 12:8 10:17 10:17 12:8
11: 12:8 8:4
14: 15:4 8:4
15: 8:4 7:7
16: 8:4 10:8 15:4 15:4 12:8"
    );
}

#[test]
fn methods_can_lead_to_themselves() {
    let run = resolve(&[(
        "Chain.roc",
        r#"Chain := [End, Link(Chain)].{
    label = |chain| match chain {
        End => "end"
        Link(inner) => inner.label()
    }
}

Ring(a) := { value : a }.{
    get = |ring| ring.value
    one = |ring, n| if n == 0 { ring.get().to_str() } else { ring.two(n - 1) }
    two = |ring, n| if n == 0 { ring.get().to_str() } else { ring.one(n - 1) }
}

first = |ring, n| if n == 0 { ring.get().to_str() } else { second(ring, n - 1) }

second = |ring, n| if n == 1 { ring.one(n) } else { first(ring, n - 1) }

name = Chain.Link(Chain.End).label()

ring = Ring.({ value: 7.U64 })

expect "${ring.one(3)}${name}" == "${second(ring, 3)}end"

run : U64 -> U64
run = |n| {
    Steps := [Last, More(Steps)].{
        count = |steps| match steps {
            Last => 0
            More(next) => next.count()
        }
    }
    Steps.More(Steps.Last).count() + n
}
"#,
    )]);
    assert_eq!(
        names(&run, "Chain.roc", 14..),
        "\
14: 14:15 14:9 Chain/Ring#get(). Chain/second(). 14:9 14:15
16: 16:16 16:10 Chain/Ring#one(). 16:16 Chain/first(). 16:10 16:16
18: Chain/Chain# Chain/Chain#Link. Chain/Chain# Chain/Chain#End. Chain/Chain#label().
20: Chain/Ring# Chain/Ring#value.
22: Chain/ring. Chain/Ring#one(). Chain/name. Chain/second(). Chain/ring.
24: Chain/run().
26: 26:4
27: 27:17
28: 26:14
29: 26:20 29:17 27:8
32: 26:4 26:20 26:4 26:14 27:8 25:7"
    );
}

/// External packages can export the same names as repository modules.
#[test]
fn a_package_from_elsewhere_is_never_taken_for_the_repository() {
    let run = resolve(&[
        (
            "main.roc",
            r#"app [main!] { far: "https://example.com/far.tar.zst" }
import far.Http
import Post

main! = |_| {
    answer = Http.get("a")
    echo!(answer.send())
    echo!(answer.title)
    match answer.kind {
        Draft => echo!("b")
        Unheard => echo!("c")
    }
    Http.send(answer)
    post = Post.new("d")
    echo!(post.send())
    Ok({})
}
"#,
        ),
        (
            "Post.roc",
            r#"Post := { title : Str, kind : [Draft, Done] }.{
    new : Str -> Post
    new = |title| { title, kind: Draft }
    send : Post -> Str
    send = |post| post.title
}
"#,
        ),
        // The local `Http` module is unrelated to the external package.
        (
            "Http.roc",
            r#"Http := [].{
    get : Str -> Str
    get = |path| path
}
"#,
        ),
    ]);
    assert_eq!(
        names(&run, "main.roc", 2..),
        "\
2: main/far/
3: Post/Post#
7: 6:4 ?send
8: 6:4 ?title
9: 6:4 ?kind
10: ?Draft
13: 6:4
14: Post/Post# Post/Post#new().
15: 14:4 Post/Post#send()."
    );
}

/// Alternative spellings per file fragment for incremental edits.
const PARTS: &[(&str, &[&[&str]])] = &[
    (
        "main.roc",
        &[
            &[
                "app [main!] { lib: \"lib/main.roc\" }\n",
                "app [main!] {}\n",
                "app [main!] { lib: \"https://example.com/a.tar.zst\" }\n",
            ],
            &[
                "import Shapes\n",
                "import Shapes exposing [Shape, area]\n",
                "import Colors as Shapes\n",
            ],
            &["import Colors\nimport parts/Util\n"],
            &["import lib.Lib\n", "import lib.Lib as Colors\n"],
            &[
                "one = Shapes.make(1)\n",
                "one : Shapes.Shape\none = { size: 1, color: Red }\n",
                "one = Shapes.best\n",
            ],
            &[
                "call = |it| it.area()\ntwo = call(one)\n",
                "call = |it| it.size\ntwo = call(one)\n",
            ],
            &["main! = |_| {\n    echo!(one.area())\n    \
             _ = one.color.mix(Colors.base).name()\n    Ok({})\n}\n"],
            &[
                "expect match one.color {\n    Red => Bool.True\n    Green(it) => it.size == 1\n    \
             _ => one.grow().size == Util.depth(one)\n}\n",
            ],
            &["both : a, Lib.Thing -> Str where [a.show : a -> Str]\n\
             both = |it, other| other.show(it.show())\n"],
        ],
    ),
    (
        "Shapes.roc",
        &[
            &["import Colors exposing [Color]\n"],
            &["Shapes := [].{\n"],
            &[
                "    Shape := { size : U64, color : Color }.{\n        area : Shape -> U64\n        \
             area = |it| it.size\n        grow : Shape -> Shape\n        \
             grow = |it| { ..it, size: it.size + 1 }\n    }\n",
                "    Shape : { color : Color, size : Color }\n",
                "    Shape := [Red, Green(Shape)].{\n        area = |it| it.size\n    }\n",
                "    Shape : Color\n",
            ],
            &[
                "    make : U64 -> Shape\n    make = |size| { size: size, color: Red }\n",
                "    make = |size| { size: size, color: Color.Red }\n",
            ],
            &[
                "    best : Shape\n    best = make(2)\n",
                "    best = make(2)\n",
                "    best : Color\n    best = Red\n",
            ],
            &["    area : Shape -> Color\n    area = |it| it.color\n"],
            &["}\n"],
        ],
    ),
    (
        "Colors.roc",
        &[
            &["import Shapes\n"],
            &["Colors := [].{\n"],
            &[
                "    Color := [Red, Green(Shapes.Shape), Blue].{\n        \
             mix : Color, Color -> Color\n        mix = |one, _| one\n        \
             name : Color -> Str\n        name = |_| \"\"\n    }\n",
                "    Color := { size : U64 }.{\n        mix = |one, two| one.size + two.size\n    }\n",
            ],
            &[
                "    base : Color\n    base = Blue\n",
                "    base = Color.Red\n",
            ],
            &["}\n"],
        ],
    ),
    (
        "parts/Util.roc",
        &[
            &[
                "import ../Shapes\n",
                "import ../Shapes exposing [Shape]\n",
                "import ../Colors as Shapes\n",
            ],
            &[
                "Util := [].{\n    depth : Shapes.Shape -> U64\n    \
             depth = |it| it.area() + it.grow().size\n}\n",
                "Util := [].{\n    depth = |it| it.area()\n    \
             all = |items| items.map(|it| it.size)\n}\n",
            ],
        ],
    ),
    (
        "lib/main.roc",
        &[&["package [Lib] {}\n", "package [Lib, Other] {}\n"]],
    ),
    (
        "lib/Lib.roc",
        &[&[
            "Lib := [].{\n    Thing := { name : Str }.{\n        show : Thing, Str -> Str\n        \
         show = |it, more| it.name.concat(more)\n    }\n}\n",
            "Lib := [].{\n    Thing : Str\n    mix = |it| it.mix()\n}\n",
        ]],
    ),
];

#[test]
fn a_file_that_nobody_can_read_could_declare_anything() {
    let shapes = "\
Shapes := { size : U64 }.{
    area : Shapes -> U64
    area = |shape| shape.size
}
";
    let app = r#"app [main!] { pf: platform "../platform/main.roc", more: "../more/main.roc" }
import Shapes
import Hidden
import more.Tools

main! = |_| {
    one : Shapes
    one = Shapes.{ size: 1 }
    _ = one.area()
    _ = Hidden.make(one).draw()
    Tools.run(one).area()
}
"#;
    let files = [
        ("app/main.roc", app),
        ("app/Shapes.roc", shapes),
        ("app/Hidden.roc", ""),
        ("more/main.roc", ""),
        ("more/Tools.roc", "Tools := [].{ run = |x| x }\n"),
        (
            "platform/main.roc",
            "platform \"\"\n    requires {} { main! : {} => {} }\n    exposes []\n    packages {}\n",
        ),
    ];
    let unreadable = ["app/Hidden.roc", "more/main.roc"];
    let run = resolve_without(&files, &unreadable);
    assert_eq!(
        names(&run, "app/main.roc", ..),
        "\
1: app/main/main!().
2: app/Shapes/Shapes#
3: ?Hidden
4: app/main/more/ ?Tools
7: 8:4 app/Shapes/Shapes#
8: app/Shapes/Shapes# app/Shapes/Shapes#size.
9: 8:4 app/Shapes/Shapes#area().
10: ?Hidden ?make 8:4 ?draw
11: ?Tools ?run 8:4 ?area"
    );
}

/// `Dog` and `Cat` share member names, so resolving `call` requires the receiver type.
const PETS: &str = r#"Dog := { name : Str }.{
    new : {} -> Dog
    new = |_| Dog.{ name: "dog" }
    call : Dog -> Str
    call = |_| "Dog.call"
}

Cat := { name : Str }.{
    new : {} -> Cat
    new = |_| Cat.{ name: "cat" }
    call : Cat -> Str
    call = |_| "Cat.call"
}

Mood := [Good, Bad]
"#;

#[test]
fn a_value_can_have_another_type_for_each_use() {
    let main = r#"import Pets
import Util

dog = Pets.Dog.new({})
cat = Pets.Cat.new({})
id = |it| it
same = id
kept = Util.keep
one = if 1 == 1 (|it, _| it) else (|it, _| it)
held = { f: |it| it }
constant = |it| |_| it
turned = constant(id)

all = |_| [
    same(dog).call(), same(cat).call(),
    kept(dog).call(), kept(cat).call(),
    one(dog, 1).call(), one(cat, 1).call(),
    (held.f)(dog).call(), (held.f)(cat).call(),
    turned(1)(dog).call(), turned(1)(cat).call(),
]

inner = |_| {
    other = id
    again = (|it| it)
    [
        other(dog).call(), other(cat).call(),
        again(dog).call(), again(cat).call(),
    ]
}

name = |pet| pet.name
name_of_dog = |pet| pet.name
names = |_| (name(dog), name({ name: "none" }), name_of_dog(dog))

is_good = |mood| match mood { Good => 1, _ => 0 }
is_bad = |mood| match mood { Bad => 1, _ => 0 }
moods = |_| (is_good(Pets.Mood.Good), is_good(Good), is_bad(Pets.Mood.Bad))

called = |pet| pet.call()
dog_called = |pet| pet.call()
calls = |_| (called(dog), called(Util.unread({})), dog_called(dog))
"#;
    let run = resolve(&[
        ("Pets.roc", &format!("Pets := [].{{\n{PETS}}}\n")),
        (
            "Util.roc",
            "Util := [].{\n    keep : a -> a\n    keep = |it| it\n    unread = |_| Missing.make({})\n}\n",
        ),
        ("main.roc", main),
    ]);
    assert_eq!(
        names(&run, "main.roc", 15..=19),
        "\
15: main/same. main/dog. Pets/Pets#Dog#call(). main/same. main/cat. Pets/Pets#Cat#call().
16: main/kept. main/dog. Pets/Pets#Dog#call(). main/kept. main/cat. Pets/Pets#Cat#call().
17: main/one. main/dog. Pets/Pets#Dog#call(). main/one. main/cat. Pets/Pets#Cat#call().
18: main/held. main/dog. Pets/Pets#Dog#call(). main/held. main/cat. Pets/Pets#Cat#call().
19: main/turned. main/dog. Pets/Pets#Dog#call(). main/turned. main/cat. Pets/Pets#Cat#call()."
    );
    assert_eq!(
        names(&run, "main.roc", 23..=28),
        "\
23: main/id().
24: 24:14
26: 23:4 main/dog. Pets/Pets#Dog#call(). 23:4 main/cat. Pets/Pets#Cat#call().
27: 24:4 main/dog. Pets/Pets#Dog#call(). 24:4 main/cat. Pets/Pets#Cat#call()."
    );
    assert_eq!(names(&run, "main.roc", 31..), "\
31: 31:8 ?name
32: 32:15 Pets/Pets#Dog#name.
33: main/name(). main/dog. main/name(). ?name main/name_of_dog(). main/dog.
35: 35:11 ?Good
36: 36:10 Pets/Pets#Mood#Bad.
37: main/is_good(). Pets/Pets# Pets/Pets#Mood# Pets/Pets#Mood#Good. main/is_good(). ?Good main/is_bad(). Pets/Pets# Pets/Pets#Mood# Pets/Pets#Mood#Bad.
39: 39:10 ?call
40: 40:14 Pets/Pets#Dog#call().
41: main/called(). main/dog. main/called(). Util/Util# Util/Util#unread(). main/dog_called(). main/dog.");
}

#[test]
fn a_method_is_not_the_only_one_if_another_could_exist() {
    let shape = "Shape := { size : U64 }.{\n    make : U64 -> Shape\n    make = |size| Shape.{ size }\n    area : Shape -> Str\n    area = |_| \"Shape.area\"\n}\n";
    let util = "Util := [].{\n    same = |it| it\n}\n";
    // A function-local type also defines `area`.
    let local = r#"import Shape
import Util

main! : List(Str) => Try({}, _)
main! = |_| {
    Local := { a : U64 }.{
        area : Local -> Str
        area = |_| "Local.area"
    }
    local = Local.{ a: 1 }
    echo!(local.area())
    echo!(Util.same(local).area())
    echo!(Shape.make(1).area())
    Ok({})
}
"#;
    let run = resolve(&[
        ("Shape.roc", shape),
        ("Util.roc", util),
        ("main.roc", local),
    ]);
    assert_eq!(
        names(&run, "main.roc", 11..),
        "\
11: 10:4 8:8
12: Util/Util# Util/Util#same(). 10:4 ?area
13: Shape/Shape# Shape/Shape#make(). Shape/Shape#area()."
    );
    // The missing module might also define `area`.
    let missing = r#"import Shape
import Circle

main! : List(Str) => Try({}, _)
main! = |_| {
    echo!(Circle.grow({}).area())
    echo!(Shape.make(1).area())
    Ok({})
}
"#;
    let run = resolve(&[
        ("Shape.roc", shape),
        ("Util.roc", util),
        ("main.roc", missing),
    ]);
    assert_eq!(
        names(&run, "main.roc", 6..),
        "\
6: ?area
7: Shape/Shape# Shape/Shape#make(). Shape/Shape#area()."
    );
}

#[test]
fn a_name_that_is_imported_and_declared_stays_open() {
    let util = "Util := [].{\n    name = \"Util.name\"\n    other = \"Util.other\"\n}\n";
    let main = r#"import Util exposing [name, other]

before = |_| (name, other)

name = "main.name"

after = |_| (name, other)
"#;
    let run = resolve(&[("Util.roc", util), ("main.roc", main)]);
    assert_eq!(
        names(&run, "main.roc", 3..),
        "\
3: ?name Util/Util#other.
7: ?name Util/Util#other."
    );
}

#[test]
fn another_file_can_mean_the_type_at_the_top_instead_of_the_one_in_the_module() {
    // For cross-file `Bar.Foo.make` the compiler picks top-level `Foo`; the resolver leaves
    // it open. Annotations, record construction and same-file calls use the nested type.
    let bar = r#"Bar := [].{
    Foo := { size : U64 }.{
        make = |size| Foo.{ size }
        map2 = |a, _, _| a
        inner = 1
    }
    Same : Same
    here = Bar.Foo.make(1)
}

Foo := { size : U64 }.{
    make = |size| Foo.{ size }
    map2 = |a, _, _| a
}

Same := [].{
    one = 1
}
"#;
    let main = r#"import Bar
import Bar exposing [Foo]

typed : Bar.Foo -> U64
typed = |foo| foo.size
made = Bar.Foo.{ size: 1 }
path = Bar.Foo.make(1)
exposed = Foo.make(1)
built = |a, b| { a, b }.Bar.Foo
only = Bar.Foo.inner
same = Bar.Same.one
main! = |_| Ok({})
"#;
    let run = resolve(&[("Bar.roc", bar), ("main.roc", main)]);
    assert_eq!(
        names(&run, "Bar.roc", 8..=8),
        "8: Bar/Bar# Bar/Bar#Foo# Bar/Bar#Foo#make()."
    );
    assert_eq!(
        names(&run, "main.roc", 4..=11),
        "\
4: main/typed(). Bar/Bar# Bar/Bar#Foo#
5: 5:9 Bar/Bar#Foo#size.
6: Bar/Bar# Bar/Bar#Foo# Bar/Bar#Foo#size.
7: ?Bar ?Foo ?make
8: ?Foo ?make
9: 9:9 9:12 ?map2 ?Bar ?Foo
10: Bar/Bar# Bar/Bar#Foo# Bar/Bar#Foo#inner.
11: Bar/Bar# Bar/Bar#Same# Bar/Same#one."
    );
}

#[test]
fn the_type_behind_a_literal_can_be_in_another_one() {
    let money = r#"Money := [].{
    Cents := { v : Str }.{
        from_quote : Str -> Try(Cents, [BadQuotedBytes(Str)])
        from_quote = |v| Ok({ v: v })
        from_numeral : Numeral -> Try(Cents, [InvalidNumeral(Str)])
        from_numeral = |_| Ok({ v: "" })
        name = |_| "Money.Cents"
    }
}
"#;
    let main = r#"import Money

Cents := [].{
    name = |_| "Cents"
}

text = "1".Money.Cents.name()
number = 1.5.Money.Cents.name()
main! = |_| Ok({})
"#;
    let run = resolve(&[("Money.roc", money), ("main.roc", main)]);
    assert_eq!(
        names(&run, "main.roc", 7..=8),
        "\
7: Money/Money#Cents#from_quote(). Money/Money# Money/Money#Cents# Money/Money#Cents#name().
8: Money/Money# Money/Money#Cents# Money/Money#Cents#name()."
    );
}

#[test]
fn an_import_goes_up_only_at_its_start() {
    let shape = "Shape := [].{\n    area = 1\n}\n";
    let run = resolve(&[
        ("app/lib/Shape.roc", shape),
        ("lib/Shape.roc", shape),
        ("app/up.roc", "import ../lib/Shape\n\narea = Shape.area\n"),
        (
            "app/later.roc",
            "import ./../lib/Shape\n\narea = Shape.area\n",
        ),
    ]);
    assert_eq!(
        names(&run, "app/up.roc", ..),
        "\
1: lib/Shape/Shape#
3: lib/Shape/Shape# lib/Shape/Shape#area."
    );
    assert_eq!(
        names(&run, "app/later.roc", ..),
        "\
1: ?Shape
3: ?Shape ?area"
    );
}

#[test]
fn names_after_an_error_do_not_mean_what_was_before_it() {
    // A missing `)` extends the call over subsequent statements.
    let call = r#"comments = |data, base| {
    len = word(data, base

comment = |raw, offset, len, cut| {
    split = match raw.split('=') {
        _ => {
        }
    }
    {
        frame: { id: key.text, offset, size: len, flags: [], warnings: cut.concat(split.warnings).concat(bad), encoding: got.encoding, body: got.body },
    }
}

picture = |data| {
    kind = word(data, 0)
    }
"#;
    let run = resolve(&[("flac.roc", call)]);
    assert_eq!(
        names(&run, "flac.roc", ..),
        "\
2: ?word 1:12 ?base
5: 4:11
10: ?key 4:16 4:24 4:29 5:4 ?bad ?got ?got
15: ?data"
    );
    // Incomplete member access must not consume the next identifier.
    let member = r#"import Styles

view = |form, target| {
    button(Styles., form.update(target))
    button(form., target)
}

button = |_, _| 1
"#;
    let styles = "Styles := [].{\n    form = 1\n    target = 2\n}\n";
    let run = resolve(&[("Styles.roc", styles), ("view.roc", member)]);
    assert_eq!(
        names(&run, "view.roc", 3..),
        "\
4: view/button(). ?Styles ?form ?target
5: view/button(). 3:8 ?target"
    );
    // The end of a function is missing.
    let end = r#"sort = |var $all| {
    len = $all.len()
    while len > 1 {
        $all = swap($all, len)

swap = |all, _| all
"#;
    let run = resolve(&[("sort.roc", end)]);
    assert_eq!(
        names(&run, "sort.roc", ..),
        "\
1: ?sort ?$all
2: ?$all ?len
3: sort/len.
4: ?$all ?swap ?$all sort/len.
6: ?swap 6:8"
    );
}

#[test]
fn a_function_sees_its_own_variable_parameters() {
    let code = r#"sum = |var $all, var $n| {
    $n = $n + $all.len()
    inner = |_| $n
    $n
}
"#;
    let run = resolve(&[("main.roc", code)]);
    assert_eq!(
        names(&run, "main.roc", ..),
        "\
2: 1:21 1:21 1:11
3: ?$n
4: 1:21"
    );
}

#[test]
fn what_grows_faster_than_the_code_is_counted() {
    let check = |files: &[(&str, &str)], path: &str, line: u32, expected: &str| {
        let run = run(&Roc, &texts(files), None);
        assert_eq!(names(&run, path, line..=line), expected);
        assert!(run.summary.unfinished > 0);
    };
    // Shared subtrees represent 2^28 logical leaves.
    let doubled = format!(
        "P(a) : (a, a)\nA := [].{{\n    x : {}U8{}\n    x = 1\n}}\n",
        "P(".repeat(28),
        ")".repeat(28)
    );
    let main = format!("import A exposing [x]\ny = x\n{}", "#".repeat(2_000_000));
    check(
        &[("A.roc", &doubled), ("main.roc", &main)],
        "main.roc",
        2,
        "2: ?x",
    );
    // Each use of `Big` instantiates every parameter.
    let parameters = format!(
        "Big({}a) := {{}}\nf : {}Big -> Big\nf = |it| it\nx = f\n",
        "a, ".repeat(20_000),
        "Big, ".repeat(20_000)
    );
    check(&[("A.roc", &parameters)], "A.roc", 4, "4: ?f");
    // Each use of `f` instantiates every method requirement.
    let methods = format!(
        "A := [].{{\n    f : a -> a where [{}a.m : a -> a]\n    f = |it| it\n}}\n",
        "a.m : a -> a, ".repeat(5_000)
    );
    let uses = format!("import A exposing [f]\nx = [{}f]\n", "f, ".repeat(5_000));
    check(
        &[("A.roc", &methods), ("main.roc", &uses)],
        "main.roc",
        1,
        "1: ?A ?f",
    );
}

#[test]
fn imports_with_the_same_name_are_compared_by_where_they_lead() {
    // Fully expanding the nested tuple alias would produce 2^40 leaves.
    let doubled = format!(
        "P(a) : (a, a)\nA := [].{{\n    x : {}U8{}\n    x = 1\n}}\n",
        "P(".repeat(40),
        ")".repeat(40)
    );
    let main = "y = x\nimport A exposing [x]\nimport A exposing [x]\n";
    let run = run(
        &Roc,
        &texts(&[("A.roc", &doubled), ("main.roc", main)]),
        None,
    );
    assert_eq!(names(&run, "main.roc", 1..=1), "1: ?x");
}

fn project() -> Texts {
    let files = PARTS.iter().map(|(path, parts)| {
        let text = parts.iter().map(|variants| variants[0]).collect::<String>();
        ((*path).to_owned(), text)
    });
    files.collect()
}

#[test]
fn an_edit_leads_to_the_same_as_a_fresh_run() {
    check::edits(&Roc, PARTS, 3);
}

#[test]
fn code_that_only_moves_changes_nothing_elsewhere() {
    check::moves(&Roc, &project());
}

#[test]
fn an_unreadable_file_could_contain_anything() {
    check::unreadable_files(&Roc, &project(), &[]);
}

#[test]
fn broken_code_and_states_are_survived() {
    check::broken_code(&Roc, &project(), 15);
    check::broken_states(&Roc, &project(), 8);
}

fn nested(before: &str, open: &str, inner: &str, close: &str, after: &str, depth: usize) -> Texts {
    let code = format!(
        "{before}{}{inner}{}{after}",
        open.repeat(depth),
        close.repeat(depth)
    );
    texts(&[("Other.roc", OTHER), ("Nested.roc", &code)])
}

/// Competing definitions expose accidental links after the nesting limit.
const OTHER: &str = "\
Other := [].{
    Point := { x : Point, y : List(Point) }.{
        id : Point -> Point
        id = |it| it
    }
    id : Str -> Str
    id = |it| it
}
";

const START: &str = "\
import Other
Mine := { x : Mine, y : U64 }.{
    id : Mine -> Mine
    id = |it| it
    plus : Mine, Mine -> Mine
    plus = |one, _| one
}
id : Mine -> Mine
id = |it| it
a : Mine
a = crash \"a\"
b : Other.Point
b = crash \"b\"
it = b
";

#[test]
fn what_is_nested_too_deep_stays_open() {
    let check = |before: &str, open: &str, inner: &str, close: &str, after: &str| {
        let before = format!("{START}{before}");
        check::nesting(&Roc, |depth| {
            nested(&before, open, inner, close, after, depth)
        });
    };
    // Each expression depends on the innermost type.
    check("c = ", "id(", "a", ")", ".y\n");
    check("c = a", ".x", "", "", ".y\n");
    check("c = a", ".id()", "", "", ".y\n");
    check("c = ", "(", "a", ")", ".y\n");
    check("c = ", "(b, ", "a", ").1", ".y\n");
    check("c =\n    a", " + a", "", "", "\nd = c.y\n");
    check("c =\n    a", " |> id", "", "", "\nd = c.y\n");
    check(
        "c =\n    ",
        "if True { ",
        "a",
        " } else { a }",
        "\nd = c.y\n",
    );
    check("c =\n    ", "match b {\n_ => ", "a", "\n}", "\nd = c.y\n");
    check("c =\n    ", "{\n", "a", "\n}", "\nd = c.y\n");
    check("c =\n    ", "(|_| ", "a", ")(b)", "\nd = c.y\n");
    check("c =\n    ", "Err(b) ?? (", "a", ")", "\nd = c.y\n");
    check("c = |_| Ok(", "Ok(", "a", ")?", ".y)\n");
    check("c = ", "\"${", "a.y.to_str()", "}\"", "\n");
    check("c = |_| {\n", "for _ in [1] {\n", "a.y\n", "}\n", "}\n");
    check("c = |", "(", "it\n", ", _)", "| it\n");
    check("c = |", "{ y: ", "it\n", " }", "| it\n");
    check("c = match b {\n", "[", "it\n", "]", " => it\n}\n");
    check(
        "c : ",
        "List(",
        "Other.Point",
        ")",
        "\nc = []\nd = c.id()\n",
    );
    check(
        "c :\n    ",
        "{ y :\n",
        "Other.Point",
        " }",
        "\nc = a\nd = c.y\n",
    );
    check("c : ", "[Mine(", "Mine", ")]", "\nc = a\n");
    check("c :\n    ", "(U8 -> ", "Mine", ")", "\nc = a\nd = c(1)\n");
    check("", "T := [].{\n", "v = a.y\n", "}\n", "d = a.y\n");
}
