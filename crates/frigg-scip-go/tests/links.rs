//! Go link targets, open names and interface implementation edges.

use frigg_scip::check::{Run, Texts, run};
use frigg_scip::{Document, File, Occurrence, SYMBOL_PREFIX, update};
use frigg_scip_go::Go;

const MODULE: &str = "module example.com/app\n";

/// Supplies a default module and records `<<name>>` positions in input order.
fn project(files: &[(&str, &str)]) -> (Texts, Vec<(String, u32, u32)>) {
    let mut wanted = Vec::new();
    let mut texts = Texts::new();
    texts.insert("go.mod".to_owned(), MODULE.to_owned());
    for (path, marked) in files {
        let mut text = String::new();
        for (index, part) in marked.split("<<").enumerate() {
            let (name, rest) = match index {
                0 => ("", part),
                _ => part.split_once(">>").expect("`<<` needs `>>`"),
            };
            if index > 0 {
                let line = text.matches('\n').count();
                let column = text.len() - text.rfind('\n').map_or(0, |at| at + 1);
                wanted.push(((*path).to_owned(), line as u32, column as u32));
            }
            text.push_str(name);
            text.push_str(rest);
        }
        texts.insert((*path).to_owned(), text);
    }
    (texts, wanted)
}

/// Strip shared symbol prefixes and identify locals by one-based definition line.
fn short(run: &Run, path: &str, symbol: &str) -> String {
    let document = &run.documents[path];
    if symbol.starts_with("local ") {
        let is_definition = |one: &&Occurrence| {
            one.is_definition && document.symbols[one.symbol as usize] == symbol
        };
        let definition = document.occurrences.iter().find(is_definition);
        let line = definition.expect("locals are defined").place.start_line;
        return format!("line {}", line + 1);
    }
    let symbol = symbol.strip_prefix(SYMBOL_PREFIX).expect("the prefix");
    let symbol = symbol.replace('`', "");
    match symbol.splitn(4, ' ').collect::<Vec<_>>()[..] {
        [mark @ ("open" | "outside"), ..] => mark.to_owned(),
        // `.` represents the module root.
        [_, module, _, name] => match name.strip_prefix(['.']) {
            Some(name) => format!("{module}{name}"),
            None => format!("{module}/{name}"),
        },
        _ => symbol,
    }
}

fn links(files: &[(&str, &str)]) -> Vec<String> {
    let (texts, wanted) = project(files);
    let run = run(&Go, &texts, None);
    assert_eq!(run.summary.unfinished, 0);
    links_in(&run, &wanted)
}

fn links_in(run: &Run, wanted: &[(String, u32, u32)]) -> Vec<String> {
    let target = |(path, line, column): &(String, u32, u32)| {
        let document = &run.documents[path];
        let mut found = document.occurrences.iter().filter(|occurrence| {
            let place = occurrence.place;
            (place.start_line, place.start_column) == (*line, *column) && !occurrence.is_definition
        });
        let Some(occurrence) = found.next() else {
            return "nothing".to_owned();
        };
        assert!(
            found.next().is_none(),
            "two links at {path}:{line}:{column}"
        );
        short(run, path, &document.symbols[occurrence.symbol as usize])
    };
    wanted.iter().map(target).collect()
}

/// Sorted implementation edges as `own: target target`.
fn implemented(files: &[(&str, &str)]) -> Vec<String> {
    let (texts, _) = project(files);
    let run = run(&Go, &texts, None);
    let mut all = Vec::new();
    for (path, document) in &run.documents {
        for declaration in &document.declarations {
            let symbol = |number: &u32| short(&run, path, &document.symbols[*number as usize]);
            let mut others = declaration
                .implements
                .iter()
                .map(symbol)
                .collect::<Vec<_>>();
            others.sort();
            if !others.is_empty() {
                all.push(format!(
                    "{}: {}",
                    symbol(&declaration.symbol),
                    others.join(" ")
                ));
            }
        }
    }
    all.sort();
    all
}

#[test]
fn names_of_packages_are_what_the_package_calls_itself() {
    let found = links(&[
        (
            "main.go",
            "package main\n\
             import (\n\
             \t\"example.com/app/go-shapes\"\n\
             \tother \"example.com/app/other\"\n\
             \t. \"example.com/app/dots\"\n\
             \t\"example.com/app/gone\"\n\
             \t\"example.org/far/v2\"\n\
             \t\"fmt\"\n\
             )\n\
             var a <<shapes>>.<<Circle>>\n\
             var b = <<other>>.<<Circle>>{}\n\
             var c = <<Dot>>()\n\
             var d <<far>>.<<Circle>>\n\
             var e = <<gone>>.<<Circle>>{}\n\
             func f() { <<fmt>>.<<Println>>(<<shapes>>.<<hidden>>, <<shapes>>.<<Gone>>) }\n",
        ),
        (
            "go-shapes/a.go",
            "package shapes\ntype Circle struct{}\nvar hidden int\n",
        ),
        ("other/a.go", "package other\ntype Circle struct{}\n"),
        ("dots/a.go", "package dots\nfunc Dot() int { return 0 }\n"),
    ]);
    let shapes = "example.com/app/go-shapes/";
    let circle = &format!("{shapes}Circle#");
    let expected = [
        shapes,
        circle,
        "example.com/app/other/",
        "example.com/app/other/Circle#",
        "example.com/app/dots/Dot().",
        "outside",
        "outside",
        "outside",
        "outside",
        "outside",
        "outside",
        shapes,
        "outside",
        shapes,
        "outside",
    ];
    assert_eq!(found, expected);
}

#[test]
fn a_name_from_outside_has_the_symbol_of_its_package() {
    let (texts, wanted) = project(&[(
        "main.go",
        "package main\n\
         import (\n\
         \t\"net\"\n\
         \tsame \"net\"\n\
         \t\"example.org/far/v2\"\n\
         )\n\
         type own struct { net.<<Conn>> }\n\
         func f(a <<net>>.<<Conn>>, b <<same>>.<<Conn>>, c *<<far>>.<<Conn>>) {\n\
         \ta.<<Close>>(); c.<<Close>>(); <<len>>(\"\")\n\
         }\n",
    )]);
    let run = run(&Go, &texts, None);
    let document = &run.documents["main.go"];
    let found = wanted.iter().map(|(_, line, column)| {
        let is_here = |one: &&Occurrence| {
            (one.place.start_line, one.place.start_column) == (*line, *column) && !one.is_definition
        };
        let occurrence = document.occurrences.iter().find(is_here);
        let occurrence = occurrence.expect("each place refers to something");
        document.symbols[occurrence.symbol as usize].as_str()
    });
    let expected = [
        "frigg outside go . net/Conn#",
        "frigg outside go . net/",
        "frigg outside go . net/Conn#",
        "frigg outside go . net/",
        "frigg outside go . net/Conn#",
        "frigg outside go . `example.org/far/v2`/",
        "frigg outside go . `example.org/far/v2`/Conn.",
        "frigg outside go . net/Conn#Close().",
        // Unknown receiver type: no package-qualified method symbol.
        "frigg outside go . Close.",
        "frigg outside go . len.",
    ];
    assert_eq!(found.collect::<Vec<_>>(), expected);
}

#[test]
fn a_name_means_the_innermost_declaration_before_it() {
    let found = links(&[
        (
            "a.go",
            "package a\n\
         import \"example.com/app/cipher\"\n\
         type T struct{ x int }\n\
         func x() int { return 1 }\n\
         func (cipher T) New(x int) (block <<cipher>>.Block) {\n\
         \tw, x := <<x>> + <<cipher>>.<<x>>, 1\n\
         \tif x := <<x>>; <<x>> > 0 {\n\
         \t\t_ = <<x>>\n\
         \t} else if y := <<x>>; y > 0 {\n\
         \t}\n\
         \tx, z := <<x>>, 2\n\
         \tfunc(x string) { _ = <<x>> }(\"\")\n\
         \ttype T struct{ next *<<T>> }\n\
         \tvar int <<int>>\n\
         \t_ = <<int>>\n\
         \treturn\n\
         }\n\
         var y = <<x>>()\n\
         var _ = <<int>>(1)\n",
        ),
        ("cipher/a.go", "package cipher\ntype Block int\n"),
    ]);
    let expected = [
        "example.com/app/cipher/",
        "line 5",
        "line 5",
        "example.com/app/T#x.",
        "line 5",
        "line 7",
        "line 7",
        "line 7",
        "line 5",
        "line 12",
        "line 13",
        "outside",
        "line 14",
        "example.com/app/x().",
        "outside",
    ];
    assert_eq!(found, expected);

    // Invalid local bindings must still shadow the package type `T`.
    let found = links(&[(
        "a.go",
        "package a\n\
         type T struct{}\n\
         type G[P any] struct{}\n\
         func f() { type T = *<<T>> }\n\
         func (g G[T]) m(T int) { _ = <<T>> }\n",
    )]);
    assert_eq!(found, ["line 4", "open"]);
}

#[test]
fn members_come_from_the_nearest_embedded_type() {
    let found = links(&[(
        "a.go",
        "package a\n\
         import \"example.org/far\"\n\
         type Base struct{ ID, Name, small int }\n\
         func (b *Base) Run() {}\n\
         type Middle struct{ *Base; Name string }\n\
         type Left struct{ Same int }\n\
         type Right struct{ Same int }\n\
         type Top struct{ Middle; Left; Right }\n\
         type Far struct{ far.Thing; Base; Own int }\n\
         type Further struct{ far.Thing; Middle }\n\
         type Named Top\n\
         type Runner interface{ Run() }\n\
         type Loop struct{ *Loop }\n\
         func f(top *Top, other Far, named Named, runner interface{ Runner; Stop() }, loop Loop, further Further) {\n\
         \t<<top>>.<<ID>>++\n\
         \ttop.<<Name>> = \"\"\n\
         \ttop.<<Run>>()\n\
         \ttop.<<Same>> = 1\n\
         \ttop.<<Left>>.<<Same>> = 1\n\
         \tother.<<ID>> = 1\n\
         \tother.<<Own>> = 1\n\
         \tother.<<small>> = 1\n\
         \tother.<<Stop>>()\n\
         \tnamed.<<ID>> = 1\n\
         \trunner.<<Run>>()\n\
         \tloop.<<Name>>()\n\
         \tfurther.<<ID>> = 1\n\
         \tTop.<<Run>>(*top)\n\
         \t_ = Top{<<Middle>>: Middle{<<Name>>: \"\"}, <<ID>>: 1}\n\
         }\n",
    )]);
    let app = "example.com/app/";
    let expected = [
        "line 14".to_owned(),
        format!("{app}Base#ID."),
        format!("{app}Middle#Name."),
        format!("{app}Base#Run()."),
        // Equal promotion depth.
        "open".to_owned(),
        format!("{app}Top#Left."),
        format!("{app}Left#Same."),
        // An external embedding could supply the same member at this depth.
        "open".to_owned(),
        format!("{app}Far#Own."),
        // External embeddings cannot supply unexported names.
        format!("{app}Base#small."),
        "outside".to_owned(),
        format!("{app}Base#ID."),
        format!("{app}Runner#Run()."),
        "open".to_owned(),
        // An unknown external member could be nearer.
        "open".to_owned(),
        format!("{app}Base#Run()."),
        format!("{app}Top#Middle."),
        format!("{app}Middle#Name."),
        format!("{app}Base#ID."),
    ];
    assert_eq!(found, expected);
}

#[test]
fn types_follow_from_values_and_calls() {
    let found = links(&[(
        "a.go",
        "package a\n\
         import (\n\t\"sync/atomic\"\n\t\"slices\"\n\t\"example.org/far\"\n)\n\
         type Item struct{ Next *Item; Tags map[string]Tag; Do func() (Tag, error) }\n\
         type Tag struct{ Text string }\n\
         func (Tag) Trim() Tag { return Tag{} }\n\
         func load() ([]Item, error) { return nil, nil }\n\
         func f(any interface{}, in chan Item, seq func(yield func(int, Tag) bool)) {\n\
         \titems, err := load()\n\
         \tfor _, item := range items {\n\
         \t\titem.<<Next>>.<<Tags>>[\"\"].<<Text>> = \"\"\n\
         \t}\n\
         \tif tag, ok := items[0].Tags[\"\"]; ok { tag.<<Trim>>().<<Text>> = \"\" }\n\
         \ttag, _ := items[1:][0].<<Do>>()\n\
         \ttag.<<Text>> = err.<<Error>>()\n\
         \tswitch it := any.(type) {\n\
         \tcase Item: it.<<Next>> = nil\n\
         \tcase *Tag, Tag: it.<<Next>> = nil\n\
         \t}\n\
         \t(<-in).<<Next>> = nil\n\
         \tfor _, tag := range seq { tag.<<Text>> = \"\" }\n\
         \tvar held atomic.Pointer[Item]\n\
         \theld.Load().<<Next>> = nil\n\
         \tslices.IndexFunc(items, func(one Item) bool { return one.<<Next>> == nil })\n\
         \tslices.Clone(items)[0].<<Next>> = nil\n\
         \tfar.Pick(items).<<Next>> = nil\n\
         \tfar.Pick(1).<<Next>> = nil\n\
         \tnew(Tag).<<Trim>>()\n\
         \t_ = [...]Item{{<<Next>>: &Item{}}}\n\
         \t_ = map[Tag]*Item{{<<Text>>: \"\"}: {<<Next>>: nil}}\n\
         \t_ = []struct{ <<Text>> int }{{<<Text>>: 1}}\n\
         }\n",
    )]);
    let app = "example.com/app/";
    let next = &format!("{app}Item#Next.");
    let text = &format!("{app}Tag#Text.");
    let trim = &format!("{app}Tag#Trim().");
    let expected = [
        next,
        &format!("{app}Item#Tags."),
        text,
        trim,
        text,
        &format!("{app}Item#Do."),
        text,
        "outside",
        next,
        // The static type remains `any`.
        "open",
        next,
        text,
        next,
        next,
        next,
        // An external function can return a project argument.
        "open",
        "outside",
        trim,
        next,
        text,
        next,
        "nothing",
        "line 34",
    ];
    assert_eq!(found, expected);
}

#[test]
fn type_parameters_get_types_from_arguments() {
    let found = links(&[(
        "a.go",
        "package a\n\
         type Item struct{ Name string }\n\
         func (i Item) Get() Item { return i }\n\
         type Getter[T any] interface{ Get() T }\n\
         type List[T any] struct{ first T; rest *List[T] }\n\
         func (l *List[E]) First() <<E>> { return l.<<first>> }\n\
         func (l *List[E]) Map[R any](to func(E) R) *List[R] { return nil }\n\
         func Map[S ~[]E, E, R any](all S, to func(E) R) []R { return nil }\n\
         func Pick[T Getter[U], U any](from T) U { return from.<<Get>>() }\n\
         func Same[T interface{ *Item }](one T) { one.<<Name>> = \"\" }\n\
         func Zero[T any]() (zero T) { return }\n\
         type Items []Item\n\
         func f(list List[Item], items Items) {\n\
         \tlist.<<First>>().<<Name>> = \"\"\n\
         \tlist.<<rest>>.rest.<<first>>.<<Name>> = \"\"\n\
         \tMap(items, func(one Item) *Item { return &one })[0].<<Name>> = \"\"\n\
         \tMap(items, Item.<<Get>>)[0].<<Name>> = \"\"\n\
         \tlist.<<Map>>(func(one Item) []Item { return nil }).First()[0].<<Name>> = \"\"\n\
         \tPick(items[0]).<<Name>> = \"\"\n\
         \tZero[Item]().<<Name>> = \"\"\n\
         \tZero[List[Item]]().First().<<Name>> = \"\"\n\
         \tOne(\n\
         \t\tstruct{ Name string }{},\n\
         \t\tstruct{ Name string }{}).<<Name>> = \"\"\n\
         \tOne(struct{ Name string }{}, struct{ Name int }{}).<<Name>> = \"\"\n\
         }\n\
         func One[T any](a, b T) T { return a }\n",
    )]);
    let app = "example.com/app/";
    let name = &format!("{app}Item#Name.");
    let first = &format!("{app}List#first.");
    let expected = [
        "line 6",
        first,
        &format!("{app}Getter#Get()."),
        name,
        &format!("{app}List#First()."),
        name,
        &format!("{app}List#rest."),
        first,
        name,
        name,
        &format!("{app}Item#Get()."),
        name,
        &format!("{app}List#Map()."),
        name,
        name,
        name,
        name,
        "line 23",
        "open",
    ];
    assert_eq!(found, expected);
}

#[test]
fn a_file_uses_what_its_own_build_has() {
    let found = links(&[
        (
            "all.go",
            "package a\nfunc f() { <<open>>(); <<rare>>(); <<twice>>(); <<tested>>() }\n",
        ),
        (
            "all_test.go",
            "package a\nfunc tested() {}\nfunc g() { <<tested>>(); <<open>>() }\n",
        ),
        (
            "mac.go",
            "//go:build darwin\n\npackage a\nfunc g2() { <<open>>(); <<rare>>() }\n",
        ),
        ("open_linux.go", "package a\nfunc open() {}\n"),
        (
            "open_other.go",
            "//go:build !linux\n\npackage a\nfunc open() {}\n",
        ),
        (
            "rare_windows.go",
            "package a\nfunc rare() {}\nfunc h() { <<open>>(); <<rare>>() }\n",
        ),
        ("twice.go", "package a\nfunc twice() {}\nfunc twice() {}\n"),
        (
            "run.go",
            "//go:build ignore\n\npackage a\nfunc open() {}\nfunc h() { <<open>>() }\n",
        ),
    ]);
    let app = "example.com/app/";
    let open = &format!("{app}open().");
    let other = &format!("{app}open(+1).");
    let expected = [
        open,
        // A portable caller uses Linux, not the Windows-only declaration.
        "open",
        "open",
        // Non-test files cannot see test-only declarations.
        "open",
        &format!("{app}tested()."),
        open,
        other,
        "open",
        other,
        &format!("{app}rare()."),
        "example.com/app [run.go]/open().",
    ];
    assert_eq!(found, expected);
}

#[test]
fn shared_calls_keep_one_link_but_alternative_builds_can_miss_references() {
    let (mut texts, wanted) = project(&[
        (
            "app.go",
            "package app\nimport \"example.com/app/notify\"\nfunc stop() { notify.<<Stopping>>() }\n",
        ),
        // The first symbol in path order is not the default build.
        (
            "notify/a_windows.go",
            "package notify\nfunc Stopping() {}\nfunc WindowsOnly() {}\n\
             func (Service) Stop() {}\nfunc (Other) Stop() {}\n",
        ),
        (
            "notify/a_windows_test.go",
            "package notify\nfunc check() { <<Stopping>>() }\n",
        ),
        (
            "notify/other.go",
            "//go:build !linux && !windows\n\npackage notify\nfunc Stopping() {}\n",
        ),
        (
            "notify/shared.go",
            "package notify\ntype Service struct{}\ntype Other struct{}\n",
        ),
        (
            "notify/z_linux.go",
            "package notify\nfunc Stopping() {}\nfunc (Service) Stop() {}\n",
        ),
        ("other/a_windows.go", "package other\nfunc Stopping() {}\n"),
    ]);
    let indexed = run(&Go, &texts, None);
    assert_eq!(indexed.summary.unfinished, 0);
    assert_eq!(
        links_in(&indexed, &wanted),
        [
            "example.com/app/notify/Stopping(+2).",
            "example.com/app/notify/Stopping().",
        ]
    );

    let mut markers = Vec::new();
    for (path, document) in &indexed.documents {
        for occurrence in &document.occurrences {
            let symbol = &document.symbols[occurrence.symbol as usize];
            if symbol.starts_with(frigg_scip::OPEN_PREFIX) {
                let place = occurrence.place;
                assert!(!occurrence.is_definition);
                assert_eq!(place.start_line, place.end_line);
                assert_eq!(place.start_column, place.end_column);
                markers.push((path.as_str(), place.start_line, place.start_column, symbol));
            }
        }
    }
    let stopping = frigg_scip::open_symbol(&Go, "Stopping");
    let stop = frigg_scip::open_symbol(&Go, "Stop");
    assert_eq!(
        markers,
        [
            ("notify/a_windows.go", 1, 5, &stopping),
            ("notify/a_windows.go", 3, 15, &stop),
            ("notify/other.go", 3, 5, &stopping),
        ]
    );

    // Removing the competing builds also clears markers on unchanged declarations.
    texts.remove("notify/z_linux.go");
    texts.remove("notify/other.go");
    let next = run(&Go, &texts, Some(&indexed));
    let symbols = &next.documents["notify/a_windows.go"].symbols;
    assert!(!symbols.contains(&stopping) && !symbols.contains(&stop));
}

#[test]
fn what_another_build_declares_hides_nothing() {
    let found = links(&[
        (
            "all.go",
            "package a\n\
             import . \"example.com/app/dots\"\n\
             type Base struct{}\n\
             func (Base) Close() {}\n\
             type T struct{ Base }\n\
             func f(t T) {\n\
             \tt.<<Close>>()\n\
             \tt.<<Sync>>()\n\
             \t<<Limit>>()\n\
             \t_ = <<max>>(1, 2)\n\
             \t<<registry>>.<<Close>>()\n\
             }\n",
        ),
        ("dots/a.go", "package dots\nfunc Limit() {}\n"),
        (
            "handle_linux.go",
            "package a\ntype Handle struct{}\nfunc (Handle) Close() {}\n",
        ),
        (
            "handle_windows.go",
            "package a\ntype Handle struct{}\nfunc (Handle) Close() {}\nfunc Limit() {}\n",
        ),
        (
            "old.go",
            "//go:build old\n\npackage a\nfunc max(a, b int) int { return a }\n",
        ),
        ("registry_windows.go", "package a\nvar registry Handle\n"),
        (
            "t_windows.go",
            "package a\nfunc (T) Close() {}\nfunc (T) Sync() {}\n",
        ),
    ]);
    let app = "example.com/app/";
    let expected = [
        &format!("{app}Base#Close()."),
        "open",
        &format!("{app}dots/Limit()."),
        "outside",
        "open",
        "open",
    ];
    assert_eq!(found, expected);

    // No build has both methods.
    let found = implemented(&[
        (
            "a.go",
            "package a\ntype T struct{}\ntype AB interface{ A(); B() }\n",
        ),
        ("a_windows.go", "package a\nfunc (T) A() {}\n"),
        ("b_darwin.go", "package a\nfunc (T) B() {}\n"),
    ]);
    assert_eq!(found, [""; 0]);
}

/// Expected file selection follows `go list`.
#[test]
fn a_build_has_the_files_that_go_takes() {
    let cases = [
        ("new.go", "//go:build go1.999\n\n"),
        // Go checks filename suffixes only before the first dot.
        ("t_windows.gen.go", ""),
        ("_old.go", ""),
        (".old.go", ""),
        ("mark.go", "\u{feff}//go:build windows\n\n"),
        ("tab.go", "//go:build\twindows\n"),
        ("twice.go", "//go:build linux\n//go:build linux\n\n"),
        ("old_way.go", "// +build windows\n\n// Package a is here.\n"),
        ("old_empty.go", "// +build\n\n"),
    ];
    for (path, header) in cases {
        let found = links(&[
            ("a.go", "package a\nfunc f() { <<max>>(1, 2) }\n"),
            (
                path,
                &format!("{header}package a\nfunc max(a, b int) {{}}\n"),
            ),
        ]);
        assert_eq!(found, ["outside"], "{path}");
    }
    let cases = [
        ("old.go", "//go:build !go1.999\n\n"),
        ("x.v2_windows.go", ""),
        ("no_line.go", "// Package a is here.\n// +build windows\n"),
        ("comment.go", "/* Here. */\n// +build windows\n\n"),
        ("inside.go", "/*\n//go:build windows\n*/\n\n"),
        ("behind.go", "/* Here. */ //go:build windows\n\n"),
    ];
    for (path, header) in cases {
        let found = links(&[
            ("a.go", "package a\nfunc f() { <<max>>(1, 2) }\n"),
            (
                path,
                &format!("{header}package a\nfunc max(a, b int) {{}}\n"),
            ),
        ]);
        assert_eq!(found, ["example.com/app/max()."], "{path}");
    }
}

#[test]
fn a_type_implements_what_its_methods_are_enough_for() {
    let found = implemented(&[
        (
            "a.go",
            "package a\n\
             import \"example.com/app/b\"\n\
             type Base struct{}\n\
             func (*Base) Close() error { return nil }\n\
             type File struct{ Base }\n\
             func (f File) Read(to []byte, _ b.Mode) (n int, err error) { return }\n\
             func (f File) hidden() {}\n\
             type Wrong struct{ Base }\n\
             func (Wrong) Read(to []int, _ b.Mode) (int, error) { return 0, nil }\n\
             type Alias = Wrong\n\
             func (*Alias) Next() (string, bool) { return \"\", false }\n\
             type Mistake error\n\
             type Bad struct{}\n\
             func (Bad) Error() string { return \"\" }\n\
             type Code uint\n\
             func (Code) Stop() {}\n\
             type Coded struct{ Code }\n\
             func (Coded) Start() {}\n\
             type Starter interface{ Start(); Stop() }\n\
             type Same struct{}\n\
             func (Same) Key() [2]string { return [2]string{} }\n\
             func (Same) Map() map[string]int { return nil }\n\
             func (Same) Tagged(struct{ A int }) {}\n\
             func (Same) Private(struct{ a int }) {}\n\
             func (Same) Shape(struct{ A [10]int }) {}\n",
        ),
        (
            "a_test.go",
            "package a\n\
             func (Bad) Wait() {}\n\
             type waiter interface{ Wait() }\n",
        ),
        (
            "b/b.go",
            "package b\n\
             type Mode = uint8\n\
             type Closer interface{ Close() error }\n\
             type Reader interface{ Read([]uint8, byte) (int, error) }\n\
             type Both interface{ Closer; Reader }\n\
             type Hidden interface{ hidden() }\n\
             type Iterator[T any] interface{ Next() (T, bool) }\n\
             type Pair[T any] interface{ Next() (T, T) }\n\
             type Empty interface{}\n\
             type Number interface{ ~int; Close() error }\n\
             type One struct{}\n\
             type OnlyOne interface{ One }\n\
             type Keyed[K comparable] interface{ Key() K }\n\
             type KeyedMap[K comparable] interface{ Map() K }\n\
             type KeyedNumber[K ~int | ~string] interface{ Key() K }\n\
             type Tagged interface{ Tagged(struct{ A int `json:\"a\"` }) }\n\
             type Private interface{ Private(struct{ a int }) }\n\
             type Eight interface{ Shape(struct{ A [010]int }) }\n\
             type Ten interface{ Shape(struct{ A [10]int }) }\n",
        ),
    ]);
    let expected = [
        "example.com/app/Bad#: example.com/app/Mistake# example.com/app/waiter#",
        "example.com/app/Bad#Wait().: example.com/app/waiter#Wait().",
        "example.com/app/Base#: example.com/app/b/Closer#",
        "example.com/app/Base#Close().: example.com/app/b/Closer#Close().",
        "example.com/app/Code#Stop().: example.com/app/Starter#Stop().",
        "example.com/app/Coded#: example.com/app/Starter#",
        "example.com/app/Coded#Start().: example.com/app/Starter#Start().",
        "example.com/app/File#: example.com/app/b/Both# example.com/app/b/Closer# \
         example.com/app/b/Reader#",
        "example.com/app/File#Read().: example.com/app/b/Reader#Read().",
        "example.com/app/Same#: example.com/app/b/Keyed# example.com/app/b/Ten#",
        "example.com/app/Same#Key().: example.com/app/b/Keyed#Key().",
        "example.com/app/Same#Shape().: example.com/app/b/Ten#Shape().",
        "example.com/app/Wrong#: example.com/app/b/Closer# example.com/app/b/Iterator#",
        "example.com/app/Wrong#Next().: example.com/app/b/Iterator#Next().",
        "example.com/app/b/Both#: example.com/app/b/Closer# example.com/app/b/Reader#",
    ];
    assert_eq!(found, expected);
}

/// A third type promotes the method into a matching method set.
#[test]
fn a_method_implements_what_others_need_that_embed_its_type() {
    let found = implemented(&[
        (
            "base/a.go",
            "package base\n\
             type Base[T any] struct{ value T }\n\
             func (b *Base[T]) Get() T { return b.value }\n\
             type Closer interface{ Close() }\n",
        ),
        (
            "a.go",
            "package a\n\
             import \"example.com/app/base\"\n\
             type Store interface{ Get() string; Close(); Put(string) }\n\
             type file struct{ *base.Base[string]; base.Closer }\n\
             func (*file) Put(string) {}\n",
        ),
    ]);
    let expected = [
        "example.com/app/base/Base#Get().: example.com/app/Store#Get().",
        "example.com/app/base/Closer#Close().: example.com/app/Store#Close().",
        "example.com/app/file#: example.com/app/Store# example.com/app/base/Closer#",
        "example.com/app/file#Put().: example.com/app/Store#Put().",
    ];
    assert_eq!(found, expected);
}

#[test]
fn generating_the_rarest_method_clears_open_implementation_markers() {
    let (mut texts, _) = project(&[
        (
            "api.go",
            "package app\ntype Stream interface { AddCleanup(func()); GeneratedContext() }\n",
        ),
        (
            "client.go",
            "package app\nimport pb \"example.com/app/proto\"\n\
             type Client struct { pb.Generated }\nfunc (*Client) AddCleanup(func()) {}\n",
        ),
    ]);
    let before = run(&Go, &texts, None);
    assert_eq!(before.summary.unfinished, 0);
    let api = &before.documents["api.go"];
    let client = &before.documents["client.go"];
    for declaration in &api.declarations {
        let target = &api.symbols[declaration.symbol as usize];
        let marker = frigg_scip::open_implementation_symbol("go", target);
        assert_eq!(
            client.symbols.contains(&marker),
            matches!(declaration.name.as_str(), "Stream" | "AddCleanup")
        );
    }
    assert!(client.declarations.iter().all(|d| d.implements.is_empty()));

    texts.insert(
        "proto/generated.go".to_owned(),
        "package proto\ntype Generated struct{}\nfunc (Generated) GeneratedContext() {}\n"
            .to_owned(),
    );
    let after = run(&Go, &texts, Some(&before));
    assert_eq!(after.summary.unfinished, 0);
    let client = &after.documents["client.go"];
    assert!(
        !client
            .symbols
            .iter()
            .any(|s| s.starts_with(frigg_scip::OPEN_PREFIX))
    );
    for name in ["Client", "AddCleanup"] {
        let declaration = client.declarations.iter().find(|d| d.name == name);
        assert_eq!(declaration.expect("declaration").implements.len(), 1);
    }
}

#[test]
fn unknown_signatures_leave_only_compatible_implementations_open() {
    let (mut texts, _) = project(&[
        // The package exists, but the generated message type is not available yet.
        ("proto/item_test.go", "package proto_test\n"),
        (
            "api/api.go",
            "package api\nimport pb \"example.com/app/proto\"\n\
             type Inference interface { Stream(func(*pb.Item), ...int) error; Ready() bool }\n\
             type Control interface { Close() }\n\
             type Backend interface { Inference; Control }\n\
             type Collector interface { Collect() }\n",
        ),
        (
            "client.go",
            "package app\nimport \"example.com/app/api\"\nimport pb \"example.com/app/proto\"\n\
             type Client struct { api.Control }\n\
             var _ api.Backend = (*Client)(nil)\n\
             func (*Client) Stream(f func(*pb.Item), opts ...int) error { return nil }\n\
             func (*Client) Ready() bool { return true }\n\
             func (*Client) Collect() {}\n",
        ),
        (
            "wrong.go",
            "package app\nimport pb \"example.com/app/proto\"\n\
             type Wrong struct{}\n\
             func (Wrong) Stream(f func(*pb.Item), opts ...string) error { return nil }\n\
             func (Wrong) Ready() bool { return true }\n",
        ),
    ]);
    let before = run(&Go, &texts, None);
    texts.insert(
        "proto/generated.go".to_owned(),
        "package proto\ntype Item struct{}\n".to_owned(),
    );
    let after = run(&Go, &texts, Some(&before));
    for (snapshot, generated) in [(&before, false), (&after, true)] {
        assert_eq!(snapshot.summary.unfinished, 0);
        let api = &snapshot.documents["api/api.go"];
        let client = &snapshot.documents["client.go"];
        let wrong = &snapshot.documents["wrong.go"];
        for declaration in &api.declarations {
            let target = &api.symbols[declaration.symbol as usize];
            let marker = frigg_scip::open_implementation_symbol("go", target);
            let name = declaration.name.as_str();
            let affected = matches!(name, "Inference" | "Backend" | "Stream" | "Ready");
            assert_eq!(
                client.symbols.contains(&marker),
                affected && !generated,
                "{name}"
            );
            assert!(!wrong.symbols.contains(&marker), "{name}");
            let implements = |doc: &Document| {
                doc.declarations.iter().any(|d| {
                    d.implements
                        .iter()
                        .any(|&i| doc.symbols[i as usize] == *target)
                })
            };
            assert_eq!(
                implements(api),
                matches!(name, "Inference" | "Control"),
                "{name}"
            );
            assert_eq!(
                implements(client),
                affected && generated || matches!(name, "Control" | "Collector" | "Collect"),
                "{name}"
            );
            assert!(!implements(wrong), "{name}");
        }
    }
}

#[test]
fn modules_find_each_other_and_what_is_vendored() {
    let use_all = "import (\n\t\"example.com/lib/net\"\n\t\"example.org/ven\"\n)\n\
                   var _ = <<net>>.<<Dial>>\nvar _ = <<ven>>.<<Get>>\n";
    let found = links(&[
        (
            "go.mod",
            "module example.com/app\nreplace example.com/lib => ./fork\n",
        ),
        ("a.go", &format!("package a\n{use_all}")),
        ("fork/go.mod", "module example.com/lib\n"),
        ("fork/net/a.go", "package net\nfunc Dial() {}\n"),
        ("lib/go.mod", "module example.com/lib\n"),
        ("lib/net/a.go", "package net\nfunc Dial() {}\n"),
        ("lib/a.go", &format!("package lib\n{use_all}")),
        (
            "vendor/example.org/ven/a.go",
            "package ven\nfunc Get() {}\n",
        ),
        // Only a replacement visible to the importer takes precedence over vendor.
        (
            "vendor/example.com/lib/net/a.go",
            "package net\nfunc Dial() {}\n",
        ),
        ("tools/go.mod", "module example.com/tools\n"),
        ("tools/a.go", &format!("package tools\n{use_all}")),
    ]);
    let expected = [
        "example.com/lib/net/",
        "example.com/lib/net/Dial().",
        "example.com/app/example.org/ven/",
        "example.com/app/example.org/ven/Get().",
        "example.com/lib/net [lib/net]/",
        "example.com/lib/net [lib/net]/Dial().",
        "example.com/app/example.org/ven/",
        "example.com/app/example.org/ven/Get().",
        "example.com/app/example.com/lib/net/",
        "example.com/app/example.com/lib/net/Dial().",
        "example.com/app/example.org/ven/",
        "example.com/app/example.org/ven/Get().",
    ];
    assert_eq!(found, expected);
}

/// Expected workspace directories follow `go list`.
#[test]
fn a_workspace_decides_for_all_of_its_modules() {
    const LIB: &str = "module example.com/lib\n";
    const GET: &str = "package lib\nfunc Get() {}\n";
    const USE: &str = "package a\nimport \"example.com/lib\"\nfunc f() { lib.<<Get>>() }\n";
    // Workspace proximity wins regardless of path order. A repeated module path adds
    // the directory to the second symbol.
    for (own, expected) in [
        ("a", "example.com/lib/Get()."),
        ("z", "example.com/lib [z/lib]/Get()."),
    ] {
        let found = links(&[
            ("go.work", &format!("use (\n\t./{own}\n\t./lib\n)\n")),
            ("lib/go.mod", LIB),
            ("lib/a.go", GET),
            (&format!("{own}/go.work"), "use (\n\t.\n\t./lib\n)\n"),
            (&format!("{own}/go.mod"), "module example.com/own\n"),
            (&format!("{own}/a.go"), USE),
            (&format!("{own}/lib/go.mod"), LIB),
            (&format!("{own}/lib/a.go"), GET),
        ]);
        assert_eq!(found, [expected]);
    }
    // Workspace members share replacements unless they conflict.
    for (replace, expected) in [
        ("", "example.com/fork/Get()."),
        ("replace example.com/lib => ../lib\n", "open"),
    ] {
        let found = links(&[
            ("go.work", "use (\n\t./a\n\t./b\n)\n"),
            (
                "a/go.mod",
                "module example.com/a\nreplace example.com/lib => ../fork\n",
            ),
            ("b/go.mod", &format!("module example.com/b\n{replace}")),
            ("b/b.go", USE),
            ("fork/go.mod", "module example.com/fork\n"),
            ("fork/a.go", GET),
            ("lib/go.mod", LIB),
            ("lib/a.go", GET),
        ]);
        assert_eq!(found, [expected]);
    }
}

#[test]
fn a_name_that_could_mean_several_things_stays_open() {
    let found = links(&[
        (
            "a.go",
            "package a\n\
             import (\n\
             \tone \"example.com/app/one\"\n\
             \tone \"example.com/app/two\"\n\
             \ttaken \"example.com/app/one\"\n\
             \t\"example.com/app/both\"\n\
             )\n\
             import . \"example.com/app/one\"\n\
             import . \"example.com/app/two\"\n\
             var taken int\n\
             type T struct{ Field int }\n\
             func (T) Field() {}\n\
             func (T) Get() T\n\
             type Named interface{ Name() T; Name() int }\n\
             type Left struct{ T }\n\
             type Right struct{ T }\n\
             type Way struct{ Left; Right }\n\
             func same[P any](one, other P) P { return one }\n\
             func f(t T, named Named, way Way) {\n\
             \t<<one>>.<<Thing>>()\n\
             \t<<taken>>.Thing()\n\
             \t<<Thing>>()\n\
             \t<<both>>.Thing()\n\
             \tt.<<Field>>()\n\
             \tnamed.<<Name>>()\n\
             \tway.<<Get>>()\n\
             \tsame(t, way).<<Get>>()\n\
             \tsame(t, t).<<Get>>()\n\
             \tvar x T\n\
             \tvar x Way\n\
             \t<<x>>.<<Get>>()\n\
             \t_ = int{<<T>>: 1}\n\
             \tgoto <<end>>\n\
             end:\n\
             end:\n\
             }\n",
        ),
        ("one/a.go", "package one\nfunc Thing() {}\n"),
        ("two/a.go", "package two\nfunc Thing() {}\n"),
        ("both/a.go", "package first\nfunc Thing() {}\n"),
        ("both/b.go", "package second\nfunc Thing() {}\n"),
    ]);
    let get = "example.com/app/T#Get().";
    let expected = [
        "open", "open", "open", "open", "open", "open", "open", "open", "open", get, "open",
        "open", "open", "open",
    ];
    assert_eq!(found, expected);
}

/// No type has a `Paint` member, isolating package ambiguity from member lookup.
#[test]
fn a_test_beside_two_packages_leaves_open_what_it_imports() {
    let found = links(&[
        ("lib/a.go", "package lib\nfunc Paint() {}\n"),
        (
            "lib/a_test.go",
            "package lib_test\n\
             import \"example.com/app/lib\"\n\
             func f() { <<lib>>.<<Paint>>() }\n",
        ),
        ("lib/b.go", "package other\nfunc New() {}\n"),
    ]);
    assert_eq!(found, ["open"; 2]);
}

#[test]
fn a_module_that_could_be_in_several_places_stays_open() {
    let a = "package a\nimport (\n\t\"example.com/lib\"\n\t\"example.com/more\"\n)\n\
             var _ = <<lib>>.<<X>>\nvar _ = <<more>>.X\n";
    let found = links(&[
        (
            "go.mod",
            "module example.com/app\n\
             replace example.com/lib v1.0.0 => ./one\n\
             replace example.com/lib v1.1.0 => ./two\n",
        ),
        ("a.go", a),
        ("one/go.mod", "module example.com/lib\n"),
        ("one/a.go", "package lib\nvar X int\n"),
        ("two/go.mod", "module example.com/lib\n"),
        ("two/a.go", "package lib\nvar X int\n"),
        ("three/go.mod", "module example.com/more\n"),
        ("three/a.go", "package more\nvar X int\n"),
        ("four/go.mod", "module example.com/more\n"),
        ("four/a.go", "package more\nvar X int\n"),
        // The malformed manifest can hide replacements or the package imported from `six`.
        ("five/go.mod", "module\n"),
        ("five/a.go", a),
        ("five/net/a.go", "package net\nvar X int\n"),
        ("six/go.mod", "module example.com/six\n"),
        (
            "six/a.go",
            "package six\nimport \"example.com/seven/net\"\nvar _ = <<net>>.<<X>>\n",
        ),
    ]);
    assert_eq!(found, ["open"; 8]);
}

#[test]
fn text_that_cannot_be_read_leaves_names_open() {
    let found = links(&[
        (
            "a.go",
            "package a\ntype T struct{ x int }\nfunc f(t T) {\n\ty := ) t. (\n\t<<y>>.<<x>>()\n}\n\
                  func g(t T) { t.<<x>>++ }\n",
        ),
        // Missing braces make block boundaries ambiguous.
        ("b.go", "package a\nfunc h() {\n\t{ <<f>>() \n"),
        (
            "c.go",
            "package a\nfunc i() {\n\t<<f>>()\n\t}\n\t<<f>>()\n}\nfunc j() { <<f>>() }\n",
        ),
    ]);
    let f = "example.com/app/f().";
    let expected = [
        "open",
        "open",
        "example.com/app/T#x.",
        "open",
        "open",
        "open",
        f,
    ];
    assert_eq!(found, expected);
}

#[test]
fn a_file_that_cannot_be_read_leaves_open_what_it_could_declare() {
    let (mut texts, wanted) = project(&[
        (
            "a.go",
            "package a\n\
             import \"example.com/app/lib\"\n\
             import . \"example.com/app/dots\"\n\
             type T struct{ Base }\n\
             type Base struct{ x int }\n\
             func f(t T) { <<lib>>.<<Get>>(); <<Limit>>++; <<open>>(); <<g>>(); t.<<x>>++ }\n",
        ),
        ("dots/a.go", "package dots\nvar Limit int\n"),
        ("g.go", "package a\nfunc g() {}\n"),
        ("lib/a.go", "package lib\nfunc Get() {}\n"),
        ("open_linux.go", "package a\nfunc open() {}\n"),
        ("open_windows.go", "package a\nfunc open() {}\n"),
        // An unreadable local package must block this vendor fallback.
        (
            "vendor/example.com/app/lib/a.go",
            "package lib\nfunc Get() {}\n",
        ),
    ]);
    let links_without = |texts: &Texts, unreadable: &str| {
        let files = texts.iter().map(|(path, text)| File {
            path: path.clone(),
            bytes: text.len() as u64,
            signature: 1,
        });
        let files = files.collect::<Vec<_>>();
        let mut run = Run::default();
        let read = |path: &str| texts.get(path).filter(|_| path != unreadable).cloned();
        let take = |path: &str, document: Option<Document>| {
            let document = document.map(|document| (path.to_owned(), document));
            run.documents.extend(document);
            Ok(())
        };
        let updated = update(&Go, 1, &files, read, None, |document| document, take);
        updated.expect("nothing here can fail");
        links_in(&run, &wanted)
    };
    let app = |name: &str| format!("example.com/app/{name}");
    let whole = [
        app("lib/"),
        app("lib/Get()."),
        app("dots/Limit."),
        app("open()."),
        app("g()."),
        app("Base#x."),
    ];
    // Missing declarations could shadow a dot import or a promoted field.
    let with_open = |open: &[usize]| {
        let mut expected = whole.clone();
        open.iter().for_each(|at| expected[*at] = "open".to_owned());
        expected
    };
    for (path, open) in [
        ("lib/a.go", &[0, 1][..]),
        ("dots/a.go", &[2]),
        ("open_linux.go", &[2, 3, 5]),
        ("g.go", &[2, 4, 5]),
    ] {
        let found = links_without(&texts, path);
        assert_eq!(found, with_open(open), "without {path}");
    }

    // Excessive name density has the same effect as an unreadable file.
    let names = "a,".repeat(3_000);
    let text = format!("package a\nfunc g() {{}}\nvar {names} a int\n");
    texts.insert("g.go".to_owned(), text);
    assert_eq!(links_without(&texts, ""), with_open(&[2, 4, 5]));
}

#[test]
fn a_new_file_without_its_package_leaves_the_package_as_it_is() {
    for new in ["", "// Later.\n", "func Late() {}\nvar Limit int\n"] {
        let found = links(&[
            (
                "a.go",
                "package a\n\
                 import \"example.com/app/lib\"\n\
                 func f() { <<lib>>.<<Get>>(); lib.<<Late>>() }\n",
            ),
            (
                "lib/a.go",
                "package lib\nfunc Get() { <<get>>() }\nfunc get() {}\n",
            ),
            ("lib/b.go", new),
            ("only/a.go", new),
            (
                "only/b/b.go",
                "package b\nimport \"example.com/app/only\"\nvar _ = <<only>>.Limit\n",
            ),
        ]);
        let app = |name: &str| format!("example.com/app/lib/{name}");
        let expected = [
            app(""),
            app("Get()."),
            "open".into(),
            app("get()."),
            "open".into(),
        ];
        assert_eq!(found, expected, "with {new:?}");
    }
}

#[test]
fn a_declaration_that_is_not_finished_does_not_lead_to_others() {
    let uses = "package a\n\
                import . \"example.com/app/dots\"\n\
                func f(top Top, stop Stopper) {\n\
                \ttop.<<ID>>++\n\
                \ttop.<<Name>>++\n\
                \ttop.Base.<<Name>>++\n\
                \tstop.<<Run>>()\n\
                \tstop.<<Stop>>()\n\
                \t<<Limit>>++\n\
                }\n";
    let base = "package a\ntype Base struct{ ID, Name int }\n";
    let dots = "package dots\nvar Limit int\n";
    let app = |name: &str| format!("example.com/app/{name}");
    let whole = "type Top struct {\n\tBase\n\tID int\n}\n\
                 type Stopper interface {\n\tRunner\n\tStop()\n}\n\
                 type Runner interface{ Run() }\n";
    let expected = |name: &str, run: &str, limit: &str| {
        let others = [app("Top#ID."), name.to_owned(), app("Base#Name.")];
        let last = [run.to_owned(), app("Stopper#Stop()."), limit.to_owned()];
        others.into_iter().chain(last).collect::<Vec<_>>()
    };
    let (name, run) = (&*app("Base#Name."), &*app("Runner#Run()."));
    let limit = &*app("dots/Limit.");
    let found = |types: &str| {
        let types = &*format!("package a\n{types}");
        links(&[
            ("a.go", uses),
            ("b.go", base),
            ("c.go", types),
            ("dots/a.go", dots),
        ])
    };
    assert_eq!(found(whole), expected(name, run, limit));
    // A partial declaration can still introduce a method or package variable.
    for start in [
        "f",
        "func",
        "func (t Top) ",
        "func (t Top) Na",
        "va",
        "var ",
        "const (",
    ] {
        let found = found(&format!("{whole}{start}\n"));
        assert_eq!(found, expected("open", run, "open"), "{start}");
    }
    for (one, other) in [
        ("\tID int\n}\n", "\tID int\n\n"),
        ("\tID int\n}\n", "\tID int\n\tNa.\n}\n"),
        ("\tStop()\n}\n", "\tStop()\n\n"),
        ("\tStop()\n}\n", "\tStop()\n\tRun.\n}\n"),
    ] {
        let found = found(&whole.replace(one, other));
        assert_eq!(
            found,
            expected(
                "open",
                if one.contains("Stop") { "open" } else { run },
                "open"
            )
        );
    }
    // Recovery must not consume the following declaration.
    for start in ["func g(a T) b.", "var g = a +", "type G = *"] {
        let text = format!(
            "package a\ntype T struct{{ x int }}\n{start}\n\nfunc f(a, b T) {{ <<a>>.<<x>>++ }}\n"
        );
        let found = links(&[("a.go", &text)]);
        assert_eq!(found, ["line 5".to_owned(), app("T#x.")], "{start}");
    }
    // Missing separators make type parameter bindings uncertain.
    let expected = |function: &str, method: &str| [function, method].map(str::to_owned);
    for (start, receiver, found) in [
        (
            "K any, V any",
            "*(Pair[K, V])",
            expected("line 5", "line 6"),
        ),
        ("K any V any", "*Pair[K, V]", expected("open", "line 6")),
        ("K any, V any", "*Pair[K V]", expected("line 5", "open")),
    ] {
        let text = format!(
            "package a\ntype K int\ntype V int\ntype Pair[A, B any] struct{{}}\n\
             func f[{start}](v <<V>>) {{}}\nfunc (p {receiver}) m(v <<V>>) {{}}\n"
        );
        assert_eq!(links(&[("a.go", &text)]), found, "{start}, {receiver}");
    }
}

#[test]
fn a_missing_bracket_does_not_change_what_names_mean() {
    let shared = "package a\n\
                  type T struct{ x int }\nfunc (T) m() U\n\
                  type U struct{ x int }\nfunc (U) m() T\n\
                  type List[P any] struct{ x P }\n\
                  func get(any) U\nfunc name() T\nvar t T\n";
    for (text, expected) in [
        // Missing delimiters in results and parameters.
        ("func f() name T) { <<name>>.<<x>> }", &["open"; 2][..]),
        ("func f(name [T) { <<name>>.<<x>> }", &["open"; 2]),
        ("func f(a map[int]Tint, T], b T) { _ = <<T>>{} }", &["open"]),
        ("var _ = func() name T) { <<name>>.<<x>> }", &["open"; 2]),
        // A missing closer changes the receiver or literal type.
        ("func f() { get(t.<<m>>().<<x>> }", &["open"; 2]),
        ("func f() { get(get(t.<<m>>()) }", &["open"]),
        ("func f() { _ = List[T{<<x>>: 1} }", &["open"]),
        // A later selector could change the inferred type of `v`.
        ("func f() { v := (t\n\tv.<<x>>++ }", &["open"]),
        ("func f() { v := t.m(1\n\tv.<<x>>++ }", &["open"]),
        // A matched index isolates its selector from the unclosed call.
        (
            "func f(all []T) { get(all[t.<<x>>].<<x>> }",
            &["example.com/app/T#x.", "open"],
        ),
        // `x` may be a key in the enclosing literal.
        (
            "func f(x int) { _ = T{a[List[int]{}, <<x>>: 1} }",
            &["open"],
        ),
        // Missing `if`, `case` or clause boundary.
        (
            "func f() { name := t; name.x > 1 {}\n<<name>>.x++ }",
            &["open"],
        ),
        (
            "func f() { switch {\ncase true:\n\tname := t\n1 > 2:\n\t<<name>>()\n} }",
            &["open"],
        ),
        (
            "func f() { switch {\ncase true:\n\ttype T = U case false:\n\t_ = <<T>>{}.<<x>>\n} }",
            &["example.com/app/T#", "example.com/app/T#x."],
        ),
        (
            "func f() { var name T for name := t; <<name>>; {} }",
            &["open"],
        ),
        // Missing `type` in the switch guard.
        (
            "func f() { switch name := any(t).() { case <<name>>: } }",
            &["open"],
        ),
        // Missing type name before the newline.
        ("type\n\tS int\n}\nvar _ <<S>>", &["open"]),
        // Incomplete results or type arguments.
        ("func (S) m()\n\treturn\n}\nvar _ = S.m().<<x>>", &["open"]),
        ("type S[<<T>> ", &["open"]),
        // Missing nested struct header before `y`.
        (
            "type S struct {\n\tT\n\ty int\n\t}\n\tz int\n}\nvar _ = S{}.<<x>>",
            &["open"],
        ),
    ] {
        let found = links(&[("a.go", shared), ("b.go", &format!("package a\n{text}\n"))]);
        assert_eq!(found, expected, "{text}");
    }
}

#[test]
fn a_statement_that_is_not_finished_does_not_lead_to_others() {
    let found = |start: &str| {
        let text = format!(
            "package a\nvar name, other int\nfunc f() {{\n\t{start}\n\t<<name>>++\n\t<<other>>++\n}}\n"
        );
        links(&[("a.go", &text)])
    };
    let other = "example.com/app/other.";
    for start in [
        "name",
        "name, x",
        "name, x.y",
        "for name",
        "for name := range x",
        "if name := x; name",
        "switch name := x.(type)",
        "var name",
        "type name",
        "x.\n\tname := 1",
        "x := \n\tname := 1",
        "var x = other +\n\tname, y := 1",
    ] {
        assert_eq!(found(start), ["open", other], "{start}");
    }
    // The incomplete tuple may be a call argument list, not a parenthesized value.
    let text =
        "package a\ntype A struct{ N int }\nfunc f(a A) {\n\tb := (a, 1)\n\t_ = b.<<N>>\n}\n";
    assert_eq!(links(&[("a.go", text)]), ["open"]);
    assert_eq!(found("name++"), ["example.com/app/name.", other]);
    assert_eq!(found("name := 1"), ["line 4", other]);
    assert_eq!(found("var name\n\tname := 1"), ["line 5", other]);
    assert_eq!(found("x[f(1, \n\tname := 1"), ["line 5", other]);
}

#[test]
fn a_member_too_far_away_stays_open() {
    let mut text = "package a\n".to_owned();
    for number in 0..60 {
        let next = number + 1;
        text += &format!("type T{number} struct{{ T{next}; own{number} int }}\n");
    }
    text += "type T60 struct{ far int }\nfunc f(near T20, t T0) { near.<<far>>++; t.<<far>>++ }\n";
    let (texts, wanted) = project(&[("a.go", &text)]);
    let run = run(&Go, &texts, None);
    assert_eq!(run.summary.unfinished, 1);
    let far = "example.com/app/T60#far.";
    assert_eq!(links_in(&run, &wanted), [far, "open"]);
}
