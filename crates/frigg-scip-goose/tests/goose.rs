//! Goose link fixtures: `‹=x›` labels a definition, `‹x›` references it and `‹x+y›`
//! references both targets. `‹?x›` marks a possible binding to `x`, `‹?›` an open name,
//! `‹!›` an external name and `‹implicit›` a block parameter without a declaration.
//! `‹@a.goose›` marks an import target. Set `GOOSE_PROGRAMS` to a directory to export
//! unmarked programs for compiler checks.

use std::collections::BTreeMap;

use frigg_scip::Document;
use frigg_scip::check::{self, Run, Texts, run};
use frigg_scip_goose::Goose;

struct Mark {
    path: String,
    line: u32,
    column: u32,
    name: String,
    says: String,
}

fn texts(files: &[(&str, &str)]) -> Texts {
    let files = files.iter();
    files
        .map(|(path, text)| ((*path).to_owned(), (*text).to_owned()))
        .collect()
}

fn read(files: &[(&str, &str)]) -> (Texts, Vec<Mark>) {
    let mut texts = Texts::new();
    let mut marks = Vec::new();
    for (path, marked) in files {
        let mut text = String::new();
        let mut rest = *marked;
        while let Some((before, after)) = rest.split_once('‹') {
            text.push_str(before);
            let (says, after) = after.split_once('›').expect("a mark has an end");
            rest = after;
            let is_path = says.starts_with('@');
            let is_part =
                |sign: char| sign.is_alphanumeric() || sign == '_' || is_path && sign == '.';
            let start = text.trim_end_matches(is_part).len();
            // The dot of `import .a;` does not belong to the path.
            let start = start + usize::from(is_path && text[start..].starts_with('.'));
            let line_start = text[..start].rfind('\n').map_or(0, |end| end + 1);
            marks.push(Mark {
                path: (*path).to_owned(),
                line: text[..start].matches('\n').count() as u32,
                column: (start - line_start) as u32,
                name: text[start..].to_owned(),
                says: says.to_owned(),
            });
        }
        text.push_str(rest);
        texts.insert((*path).to_owned(), text);
    }
    (texts, marks)
}

fn at(document: &Document, line: u32, column: u32) -> Vec<(&str, bool)> {
    let all = document.occurrences.iter().filter(|occurrence| {
        (occurrence.place.start_line, occurrence.place.start_column) == (line, column)
    });
    let all = all.map(|occurrence| {
        let symbol = document.symbols[occurrence.symbol as usize].as_str();
        (symbol, occurrence.is_definition)
    });
    all.collect()
}

/// Local symbol numbers are unique only within a file.
fn everywhere(path: &str, symbol: &str) -> String {
    if symbol.starts_with("local ") {
        format!("{path} {symbol}")
    } else {
        symbol.to_owned()
    }
}

#[track_caller]
fn check(files: &[(&str, &str)]) {
    let (texts, marks) = read(files);
    if let Some(directory) = std::env::var_os("GOOSE_PROGRAMS") {
        let line = std::panic::Location::caller().line();
        let directory = std::path::Path::new(&directory).join(line.to_string());
        for (path, text) in &texts {
            let path = directory.join(path);
            std::fs::create_dir_all(path.parent().expect("a file is in a directory"))
                .expect("the directory can be created");
            std::fs::write(path, text).expect("the file can be written");
        }
    }
    let run = run(&Goose, &texts, None);
    assert_eq!(run.summary.unfinished, 0);
    let symbols = |mark: &Mark, is_definition: bool| {
        let all = at(&run.documents[&mark.path], mark.line, mark.column).into_iter();
        let all = all.filter(|(_, is_declared)| *is_declared == is_definition);
        all.map(|(symbol, _)| everywhere(&mark.path, symbol))
            .collect::<Vec<_>>()
    };
    let mut declared = BTreeMap::new();
    for mark in &marks {
        if let Some(label) = mark.says.strip_prefix('=') {
            let symbol = symbols(mark, true);
            let place = format!("{}:{} {}", mark.path, mark.line + 1, mark.name);
            assert_eq!(symbol.len(), 1, "nothing is declared at {place}");
            let candidate = frigg_scip::open_candidate_symbol("goose", &symbol[0]);
            declared.insert(candidate, format!("?{label}"));
            declared.insert(symbol[0].clone(), label.to_owned());
        }
    }
    for path in texts.keys() {
        let file = at(&run.documents[path], 0, 0)
            .into_iter()
            .find(|(_, is_declared)| *is_declared);
        let (symbol, _) = file.expect("every file is declared");
        declared.insert(symbol.to_owned(), path.clone());
    }
    let mut wrong = Vec::new();
    for mark in marks.iter().filter(|mark| !mark.says.starts_with('=')) {
        let found = symbols(mark, false);
        let found = found.iter().map(|symbol| match declared.get(symbol) {
            Some(label) => label.as_str(),
            None if symbol.starts_with("frigg open ") => "?",
            None if symbol.starts_with("frigg outside ") => "!",
            None if symbol == frigg_scip::IMPLICIT_BLOCK_PARAMETER => "implicit",
            None => symbol.as_str(),
        });
        let mut found = found.collect::<Vec<_>>();
        if found.is_empty() {
            found.push("nothing");
        }
        found.sort_unstable();
        let mut wanted = mark
            .says
            .trim_start_matches('@')
            .split('+')
            .collect::<Vec<_>>();
        wanted.sort_unstable();
        if found != wanted {
            let place = format!("{}:{} {}", mark.path, mark.line + 1, mark.name);
            wrong.push(format!(
                "{place} is {}, not {}",
                found.join("+"),
                wanted.join("+")
            ));
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

// --- Programs ---

#[test]
fn everything_that_a_program_loads_is_visible_in_all_of_its_files() {
    check(&[
        (
            "main.goose",
            "import shapes‹@shapes.goose›;
import .parts.report‹@parts/report.goose›;
fn main() { report‹report›(area‹area›(Circle‹Circle› { r‹r›: 2.0 })); }
fn unit‹=unit›() -> i64 { 1 }
",
        ),
        (
            "shapes.goose",
            "struct Circle‹=Circle› { r‹=r›: f64 }
fn area‹=area›(c‹=c›: Circle‹Circle›) -> f64 { c‹c›.r‹r› * c‹c›.r‹r› * PI‹PI› }
let PI‹=PI› = 3.0;
",
        ),
        (
            "parts/report.goose",
            "fn report‹=report›(x: f64) { print(x, unit‹unit›()); }\n",
        ),
    ]);
}

#[test]
fn a_name_that_differs_between_programs_is_open() {
    check(&[
        (
            "one.goose",
            "import a;\nimport shared;\nfn main() { run‹a›(); start(); }\n",
        ),
        (
            "two.goose",
            "import b;\nimport shared;\nfn main() { run‹b›(); start(); }\n",
        ),
        ("a.goose", "fn run‹=a›() { print(\"a\"); }\n"),
        ("b.goose", "fn run‹=b›() { print(\"b\"); }\n"),
        (
            "shared.goose",
            "fn start() { run‹?›(); stop‹stop›(); }\nfn stop‹=stop›() {}\n",
        ),
    ]);
}

/// A repository declaration remains possible even when no visible import supplies it.
#[test]
fn what_the_repository_has_elsewhere_is_open() {
    let elsewhere = ("elsewhere.goose", "fn helper() {}\n");
    check(&[
        elsewhere,
        ("part.goose", "fn run() { helper‹?›(); nobody‹!›(); }\n"),
    ]);
    check(&[
        elsewhere,
        ("part.goose", "fn run() { helper‹?›(); nobody‹!›(); }\n"),
        ("main.goose", "import part;\nfn main() { run(); }\n"),
        // A partial program sharing `part.goose` does not override the complete program.
        ("other.goose", "import .part;\nimport .gone;\n"),
    ]);
}

#[test]
fn an_import_without_its_file_can_mean_the_others_with_the_name() {
    let shared = ("shared/common.goose", "fn put‹=put›() {}\n");
    check(&[
        (
            "app/main.goose",
            "import wire‹@one/wire.goose›;\nfn main() { put‹put›(); size‹size›(); }\n",
        ),
        (
            "one/wire.goose",
            "import shared.common‹@shared/common.goose›;\nfn size‹=size›() {}\n",
        ),
        shared,
    ]);
    // Both import alternatives share `put`, but each declares its own `size`.
    check(&[
        (
            "app/main.goose",
            "import wire‹?›;\nfn main() { put‹put›(); size‹?›(); gone‹!›(); }\n",
        ),
        ("one/wire.goose", "import shared.common;\nfn size() {}\n"),
        ("two/wire.goose", "import shared.common;\nfn size() {}\n"),
        shared,
    ]);
}

#[test]
fn packages_have_their_own_directories() {
    check(&[
        (
            "main.goose",
            "import util‹@lib/util.goose› from \"./lib\";
import web‹!› from \"github.com/someone/web@v1\";
import util.more‹@lib/more.goose›;
import helper‹@helper.goose›;
fn main() { util‹util›::run‹run›(); util::more‹more›(); web‹!›::serve‹!›(); help‹own›(); }
",
        ),
        ("helper.goose", "fn help‹=own›() {}\n"),
        (
            "lib/util.goose",
            "namespace util‹=util›;\nimport helper‹@lib/helper.goose›;\nfn run‹=run›() { help‹help›(); }\n",
        ),
        (
            "lib/more.goose",
            "namespace util;\nfn more‹=more›() { help‹help›(); }\n",
        ),
        ("lib/helper.goose", "namespace util;\nfn help‹=help›() {}\n"),
    ]);
}

#[test]
fn a_shared_package_requires_the_same_source_as_the_program() {
    let tools = (
        "lib/tools/tools.goose",
        "namespace tools;\nfn twice‹=twice›(x: i64) -> i64 { x * 2 }\n",
    );
    let other = (
        "other/tools.goose",
        "namespace tools;\nfn twice‹=other›(x: i64) -> i64 { x * 3 }\n",
    );
    let good = (
        "app/main.goose",
        "import greet from \"../lib/greet\";
import tools from \"../lib/tools\";
fn main() { print(tools::twice‹twice›(4)); }
",
    );
    let wrong = (
        "wrong.goose",
        "import greet from \"./lib/greet\";
import tools from \"./other\";
fn main() { print(tools::twice‹other›(4)); }
",
    );
    let missing = (
        "missing.goose",
        "import greet from \"./lib/greet\";\nfn main() {}\n",
    );
    let greet = "lib/greet/greet.goose";
    check(&[
        tools,
        other,
        good,
        wrong,
        missing,
        (
            greet,
            "namespace greet;
import tools‹@lib/tools/tools.goose› from \"../tools\";
fn hello() { print(tools::twice‹twice›(21)); }
",
        ),
    ]);
    // A requirement cannot declare a package or use a different one with the same name.
    for root in [wrong, missing] {
        check(&[
            tools,
            other,
            root,
            (
                greet,
                "namespace greet;\nimport tools‹?› from \"../tools\";\nfn hello() { print(tools::twice‹?›(21)); }\n",
            ),
        ]);
    }
    // Without a requirement both roots are valid and disagree.
    check(&[
        tools,
        other,
        good,
        wrong,
        (
            greet,
            "namespace greet;\nfn hello() { print(tools::twice‹?›(21)); }\n",
        ),
    ]);
}

// --- Namespaces ---

#[test]
fn names_are_looked_for_in_their_own_namespace_first() {
    check(&[
        (
            "main.goose",
            "import image;
namespace g‹=g› = image‹image›;
fn blur‹=global›(n: i64) -> i64 { n }
fn image‹image›::sharpen‹=sharpen›(n: i64) -> i64 { edge‹edge›(n) }
fn main() {
    print(blur‹global›(1), image‹image›::blur‹blur›(1), g‹g›::blur‹blur›(1));
    print(image::sharpen‹sharpen›(1), image::all‹all›(Pixel‹!› { value: 1 }));
}
struct Pixel { value: i64 }
"
            .replace("Pixel‹!›", "image::Pixel‹Pixel›")
            .leak(),
        ),
        (
            "image.goose",
            "namespace image‹=image›;
struct Pixel‹=Pixel› { value‹=value›: i64 }
fn blur‹=blur›(n: i64) -> i64 { ::blur‹global›(n) + edge‹edge›(n) }
fn edge‹=edge›(n: i64) -> i64 { n }
fn all‹=all›(p: Pixel‹Pixel›) -> i64 { blur‹blur›(p.value‹value›) }
",
        ),
    ]);
}

#[test]
fn a_call_with_a_dot_starts_in_the_namespace_of_the_type() {
    check(&[
        (
            "main.goose",
            "import audio_file;
fn length‹=global›(n: i64) -> i64 { n }
fn main() {
    let clip = clips::Clip { samples: 3 };
    print(clip.length‹length›(), 4.length‹global›(), clip.samples‹samples›);
}
",
        ),
        (
            "audio_file.goose",
            "namespace clips;
struct Clip { samples‹=samples›: i64 }
fn length‹=length›(c: Clip&) -> i64 { c.samples‹samples› }
",
        ),
    ]);
}

#[test]
fn a_partial_import_does_not_hide_qualified_enum_variants() {
    check(&[
        (
            "adapter.goose",
            "import cache;
import plan;
import helper‹?›;
fn check(CacheHit‹=local›: Record) {
    print(CacheHit‹local›.Invalid‹field›, db::CacheHit‹hit›.Invalid‹invalid›);
    print(db::CacheAction‹action›.Expire‹expire›, db::CacheAction‹action›.Delete‹delete›);
    print(sql::Plan.Invalid‹bad_plan›, sql::Plan.Expire‹expire_plan›);
}
struct Record { Invalid‹=field›: i64 }
",
        ),
        (
            "cache.goose",
            "namespace db;
enum CacheHit‹=hit› { Invalid‹=invalid› }
enum CacheAction‹=action› { Delete‹=delete›, Expire‹=expire› }
",
        ),
        (
            "plan.goose",
            "namespace sql; enum Plan { Invalid‹=bad_plan›, Expire‹=expire_plan› }\n",
        ),
        // Without a program root, the suffix match cannot resolve this import.
        ("vendor/helper.goose", "fn helper() {}\n"),
    ]);
}

/// The compiler skips unused generics.
#[test]
fn a_name_without_its_namespace_is_open() {
    check(&[
        (
            "main.goose",
            "import image;
fn main() {}
fn unused<T>(p: Pixel‹?›&, d: Dot‹!›&, t: T) { blur‹?›(p); image‹image›::value‹!›(); value‹!›(); }
",
        ),
        (
            "image.goose",
            "namespace image‹=image›;
struct Pixel { value: i64 }
fn blur(p: Pixel&) {}
",
        ),
    ]);
}

#[test]
fn names_of_packages_are_outside_even_if_the_repository_has_them_too() {
    check(&[
        (
            "main.goose",
            "import tools;
import web from \"github.com/someone/web@v1\";
fn main() { web‹!›::serve‹!›(web::Config‹!› {}, web::PORT‹!›); tools‹tools›::serve‹serve›(); args‹!›(); }
",
        ),
        // The package can load `os`, which has `args`.
        (
            "tools.goose",
            "namespace tools‹=tools›;
struct Config {}
let PORT = 80;
fn serve‹=serve›() {}
fn args() {}
",
        ),
    ]);
}

// --- Overloads ---

#[test]
fn a_generic_call_can_dispatch_to_an_importers_namespace_extension() {
    check(&[
        (
            "http.goose",
            "namespace http;
import tls from \"github.com/someone/tls@v1\";
struct Default {}
fn hello‹=base›(c: Default&, conn: tls::Conn) {}
fn plain‹=plain›<C>(chooser‹=chooser›: C&, conn: tls::Conn) {
    hello‹base+custom›(chooser‹chooser›, conn);
}
fn server‹=one›(conn: tls::Conn) { var c = Default {}; plain‹plain›(c, conn); }
fn server‹=two›(conn: tls::Conn, c) { plain‹plain›(c, conn); }
fn concrete(c: Default&, conn: tls::Conn) { hello‹base›(c, conn); }
fn other(c: Default&, conn: tls::Conn) {}
fn unused<C>(c: C&, conn: tls::Conn) { other‹?›(c, conn); hello‹?›(conn, conn); }
",
        ),
        (
            "test/tls/choose.goose",
            "import http‹@http.goose› from \"../../\";
import tls from \"github.com/someone/tls@v1\";
struct Chooser {}
fn http::hello‹=custom›(c: Chooser&, conn: tls::Conn) {}
fn http::hello(c: Chooser&, conn: tls::Conn, extra: bool) {}
fn http::other(c: Chooser&, ctx: tls::Context) {}
fn run(conn: tls::Conn) { var c = Chooser {}; http::server‹two›(conn, c); }
fn main() {}
",
        ),
        (
            "example/main.goose",
            "import http from \"../\";
import tls from \"github.com/someone/tls@v1\";
fn run(conn: tls::Conn) { http::server‹one›(conn); }
fn main() {}
",
        ),
    ]);
}

#[test]
fn generic_methods_follow_receiver_namespaces_for_a_shared_protocol() {
    check(&[
        (
            "protocol.goose",
            "namespace protocol;
enum Op { Check }
enum Status { Ok }
fn apply<S>(s: S&, bytes: const u8[:]) -> Status {
    s.step‹files+fixture+disk+?files+?fixture+?disk›(Op.Check, 0, bytes)
}
fn forward<S>(s: S&) -> Status { apply(s, \"\") }
fn unused<S, T>(s: S&, n: T) {
    s.step‹?›(Op.Check, n, \"\");
    s.tick‹?›(0);
}
",
        ),
        (
            "store.goose",
            "namespace store;
import protocol;
struct Files {}
fn step‹=files›(f: Files&, op: protocol::Op, n: i64, data: const u8[:]) -> protocol::Status { protocol::Status.Ok }
fn tick(f: Files&, n: i64) {}
",
        ),
        (
            "wrapper.goose",
            "import store;
import debug;
struct Fixture { files: store::Files }
fn step‹=fixture›(s: Fixture&, op: protocol::Op, n: i64, data: const u8[:]) -> protocol::Status {
    store::step‹files›(s.files, op, n, data)
}
fn tick(s: Fixture&, n: i64) {}
fn main() {
    var s = Fixture { files: store::Files {} };
    print(protocol::forward(s), protocol::forward(s.files));
}
",
        ),
        // An unrelated missing import keeps the initial all-namespace lookup open.
        (
            "test.goose",
            "import protocol;
import support;
struct Disk {}
fn step‹=disk›(s: Disk&, op: protocol::Op, n: i64, data: const u8[:]) -> protocol::Status { protocol::Status.Ok }
fn main() { var d = Disk {}; print(protocol::forward(d)); }
",
        ),
        (
            "debug.goose",
            "namespace debug;
import store;
struct Trace { step: i64 }
struct Clock {}
fn step(f: store::Files&, op: protocol::Op, n: i64, data: const u8[:]) -> protocol::Status { protocol::Status.Ok }
fn step(t: Trace&, op: protocol::Op, n: i64, data: const u8[:]) -> protocol::Status { protocol::Status.Ok }
fn step(c: Clock&, op: bool, n: i64, data: const u8[:]) -> protocol::Status { protocol::Status.Ok }
",
        ),
    ]);
}

#[test]
fn observed_receivers_select_method_overloads_with_implicit_conversions() {
    let files = [
        (
            "render.goose",
            "namespace render;
fn submit<S>(s: S&) -> bool {
    var samples: i32[>..] = [];
    fn nested<T>(s: T&) { s.consume‹?›(samples); }
    return s.consume‹a+b+mock+?a+?b+?mock›(samples);
}
fn one<S>(s: S&) -> bool {
    var samples: i32[>..] = [];
    return s.consume‹a+?a›(samples);
}
fn unused<S>(s: S&) {
    var samples: i32[>..] = [];
    s.consume‹?›(samples);
}
fn uncertain<S, T>(s: S&, arg: T) { s.consume‹?›(arg); }
fn run<S, Use: fn(S&)>() { var s = S { .. }; Use(s); }
// This fallback is visible only in programs lacking the selected receiver namespace.
fn consume<T>(s: T&, samples: i32[>..]&) -> bool { false }
",
        ),
        (
            "first.goose",
            "namespace backend;
import render;
struct Device {}
fn consume‹=a›(s: const Device&, samples: const i32[:]) -> bool { true }
fn consume(s: Device&, samples: const bool[:]) -> bool { false }
fn forward(s: Device&) -> bool { render::submit(s) && render::one(s) }
fn probe<T>(s: Device&, x: T) { render::uncertain(s, x); }
fn direct(s: Device&, samples: i32[>..]&) -> bool { s.consume‹a›(samples) }
",
        ),
        (
            "second.goose",
            "namespace backend;
import render;
struct Device {}
fn consume(s: Device&, samples: const i32[:]) -> bool { false }
fn consume‹=b›(s: Device&, samples: i32[>..]&) -> bool { true }
fn forward(s: Device&) -> bool { render::submit(s) }
fn direct(s: Device&, samples: i32[>..]&) -> bool { consume‹b›(s, samples) }
",
        ),
        ("one.goose", "import first;\nfn main() {}\n"),
        ("two.goose", "import second;\nfn main() {}\n"),
        (
            "mock.goose",
            "namespace mock;
import render;
struct Device {}
fn consume‹=mock›(s: Device&, samples: const i32[:]) -> bool { true }
struct Extra {}
fn consume(s: Extra&, samples: const i32[:]) -> bool { false }
struct Blocked { consume: i32 }
fn consume(s: Blocked&, samples: const i32[:]) -> bool { false }
fn blocked<T>(s: Blocked&, x: T) { render::submit(s); }
",
        ),
        (
            "main.goose",
            "import mock;
import missing;
fn consume(s: mock::Device&, samples: i32[>..]&) -> bool { false }
fn main() { render::run<mock::Device>() { s => print(render::submit(s)); }; }
",
        ),
    ];
    check(&files);
    // The overloads stay visible. Only the second concrete forwarding call disappears.
    let (mut texts, _) = read(&files);
    let before = run(&Goose, &texts, None);
    texts.insert(
        "second.goose".into(),
        texts["second.goose"].replace("render::submit(s)", "true"),
    );
    let next = run(&Goose, &texts, Some(&before));
    let fresh = run(&Goose, &texts, None);
    assert_ne!(
        before.documents["render.goose"],
        next.documents["render.goose"]
    );
    assert_eq!(next.documents, fresh.documents);
    assert_eq!(next.state, fresh.state);
}

#[test]
fn constructed_generic_receivers_use_the_selected_calls_explicit_type() {
    let files = [
        (
            "api.goose",
            "namespace api;
struct Options {}
fn close<S>(s: S&) {}
fn run‹=options›<S, Use: fn(S&)>(options: Options = Options {}) {
    var s = S { .. };
    s.open‹first+second+?first+?second›(options);
    defer { if s.active‹a+b+?a+?b› { s.close‹end_a+end_b+?end_a+?end_b›(); } }
    { var s = devices::Other { .. }; s.close‹other›(); }
    fn nested<S>() { var s = S { .. }; s.close‹?›(); }
    Use(s);
    s.close‹end_a+end_b+?end_a+?end_b›();
}
fn run‹=count›<S, Use: fn(S&)>(count: i64) {
    let s = S { .. };
    print(s.active‹c+?c›);
    Use(s);
}
fn unused<S>() { var s = S { .. }; print(s.active‹?›); s.open‹?›(Options {}); }
",
        ),
        (
            "devices.goose",
            "namespace devices;
import api;
struct First { active‹=a›: bool = false }
struct Second { active‹=b›: bool = false }
struct Other { active‹=c›: bool = false }
fn open‹=first›(s: First&, options: api::Options) {}
fn open(s: First&, options: bool) {}
fn open‹=second›(s: Second&, options: api::Options) {}
fn open(s: Other&, options: api::Options) {}
fn close‹=end_a›(s: First&) {}
fn close‹=end_b›(s: Second&) {}
fn close‹=other›(s: Other&) {}
fn forward<F: fn(First&)>(options: api::Options) { api::run‹options›<First>(options, F); }
",
        ),
        (
            "main.goose",
            "import devices;
fn unknown<T>(x: T) { api::run<devices::Other>(x) { s => print(s); }; }
fn main() {
    api::run‹options›<devices::Second>() { s => s.close‹end_b›(); };
    api::run‹count›<devices::Other>(1) { s => s.close‹other›(); };
}
",
        ),
    ];
    check(&files);
    let (mut texts, _) = read(&files);
    let before = run(&Goose, &texts, None);
    texts.insert(
        "main.goose".into(),
        texts["main.goose"].replace("devices::Second", "devices::First"),
    );
    let next = run(&Goose, &texts, Some(&before));
    let fresh = run(&Goose, &texts, None);
    assert_ne!(before.documents["api.goose"], next.documents["api.goose"]);
    assert_eq!(next.documents, fresh.documents);
    assert_eq!(next.state, fresh.state);
}

#[test]
fn constructed_types_are_not_value_arguments_or_unique_name_guesses() {
    check(&[(
        "main.goose",
        "struct A { active‹=a›: bool = true, id‹=first›: i64 = 1 }
struct B { id‹=second›: i64 = 2 }
fn close‹=close›(s: A&) {}
fn visit<S, T>(arg: T&) {
    var s = S { .. };
    print(s.id‹first+?first›, arg.id‹second+?second›);
    print(s.active‹a+?a›);
    s.close‹close+?close›();
}
fn forward(arg: B&) { visit<A>(arg); }
fn unused<S>() { var s = S { .. }; print(s.active‹?›); s.close‹?›(); }
fn indirect<A>() { unused<A>(); }
fn main() {
    var arg = B { .. };
    forward(arg);
    fn unused<S>() {}
    unused<A>();
}
",
    )]);
}

#[test]
fn constructed_locals_supply_receivers_only_to_the_selected_overload() {
    let files = [
        (
            "render.goose",
            "namespace render;
fn submit‹=flag›<S>(s: S&, flag: bool) -> bool {
    var samples: i32[>..] = [];
    return s.consume‹screen+?screen›(samples);
}
fn submit‹=count›<S>(s: S&, count: i64) -> bool {
    var samples: i32[>..] = [];
    return s.consume‹printer+?printer›(samples);
}
",
        ),
        (
            "devices.goose",
            "namespace devices;
struct Screen {}
struct Printer {}
struct Other {}
fn consume‹=screen›(s: Screen&, samples: const i32[:]) -> bool { true }
fn consume‹=printer›(s: Printer&, samples: const i32[:]) -> bool { true }
fn consume(s: Other&, samples: const i32[:]) -> bool { true }
",
        ),
        (
            "main.goose",
            "import render;
import devices;
fn ambiguous<T>(mode: T) {
    var out = devices::Other {};
    render::submit(out, mode);
}
fn main() {
    var out = devices::Screen { .. };
    {
        var out = devices::Printer { .. };
        assert(render::submit‹count›(out, 1));
    }
    assert(render::submit‹flag›(out, true));
}
",
        ),
    ];
    check(&files);
    // Only the local initializer changes. Both method declarations stay visible.
    let (mut texts, _) = read(&files);
    let before = run(&Goose, &texts, None);
    texts.insert(
        "main.goose".into(),
        texts["main.goose"].replace("devices::Screen", "devices::Printer"),
    );
    let next = run(&Goose, &texts, Some(&before));
    let fresh = run(&Goose, &texts, None);
    assert_ne!(
        before.documents["render.goose"],
        next.documents["render.goose"]
    );
    assert_eq!(next.documents, fresh.documents);
    assert_eq!(next.state, fresh.state);
}

#[test]
fn generic_methods_can_share_an_argument_from_another_project_namespace() {
    check(&[
        ("model.goose", "namespace model;\nstruct State {}\n"),
        (
            "scan.goose",
            "namespace scan;
import model;
import binary;
struct Plain {}
fn feed‹=plain›(p: Plain&, s: model::State&, data: const u8[:]) {}
fn reset(p: Plain&, s: model::State&) {}
fn inspect(p: Plain&, r: binary::Reader&) {}
fn run<R>(reader: R&, data: const u8[:]) {
    var s = model::State {};
    reader.feed‹plain+wide+?plain+?wide›(s, data[1..]);
}
fn unused<R, T>(reader: R&, s: model::State&, data: T, r: binary::Reader&) {
    reader.feed‹?›(s, data);
    reader.reset‹?›(s);
    reader.inspect‹?›(r);
}
",
        ),
        (
            "fast.goose",
            "namespace fast;
import scan;
struct Wide {}
fn feed‹=wide›(w: Wide&, s: model::State&, data: const u8[:]) {}
fn reset(w: Wide&, s: model::State) {}
fn inspect(w: Wide&, r: binary::Reader&) {}
struct Other {}
struct State {}
fn feed(o: Other&, s: State&, data: const u8[:]) {}
",
        ),
        (
            "main.goose",
            "import fast;
fn main() {
    var p = scan::Plain {};
    var w = fast::Wide {};
    scan::run(p, \"abcd\");
    scan::run(w, \"abcd\");
    var s = model::State {};
    p.feed‹plain›(s, \"abcd\");
    w.feed‹wide›(s, \"abcd\");
}
",
        ),
    ]);
}

#[test]
fn generic_methods_can_share_a_protocol_through_the_result_alone() {
    check(&[
        (
            "protocol.goose",
            "namespace protocol;
enum Status { Ok, Error }
fn read<S>(s: S&, out: u8[>..]&) -> Status {
    var scratch: u8[>..] = [];
    if s.pull‹files+fixture+?files+?fixture›(scratch) != Status.Ok { return Status.Error; }
    s.pull‹files+fixture+?files+?fixture›(out)
}
fn unused<S>(s: S&) {
    s.tally‹?›(0);
    s.remote‹?›(0);
    s.mixed‹?›(0);
}
",
        ),
        (
            "store.goose",
            "namespace store;
import protocol;
enum State { Ok }
struct Files {}
fn pull‹=files›(f: Files&, buf: u8[>..]&) -> protocol::Status { protocol::Status.Ok }
fn pull(f: Files&, n: i64) -> protocol::Status { protocol::Status.Ok }
fn tally(f: Files&, n: i64) -> i64 { n }
fn remote(f: Files&, n: i64) -> State { State.Ok }
fn mixed(f: Files&, n: i64) -> protocol::Status { protocol::Status.Ok }
",
        ),
        (
            "main.goose",
            "import store;
struct Fixture { files: store::Files }
fn pull‹=fixture›(s: Fixture&, bytes: u8[>..]&) -> protocol::Status {
    store::pull‹files›(s.files, bytes)
}
fn tally(s: Fixture&, n: i64) -> i64 { n }
fn remote(s: Fixture&, n: i64) -> store::State { store::State.Ok }
fn mixed(s: Fixture&, n: i64) -> protocol::Status { protocol::Status.Ok }
struct Other {}
fn mixed(o: Other&, n: i64) -> bool { false }
fn main() {
    var s = Fixture { files: store::Files {} };
    var out: u8[>..] = [];
    print(protocol::read(s, out), protocol::read(s.files, out));
}
",
        ),
    ]);
}

#[test]
fn generic_observers_can_share_a_slice_and_scalar_without_a_named_type() {
    check(&[
        (
            "pager.goose",
            "namespace pager;
fn publish<S>(observer: S&, offset: i64) {
    observer.phase‹pause+recovery+cut+?pause+?recovery+?cut›(\"synced\", 0);
    observer.phase‹pause+recovery+cut+?pause+?recovery+?cut›(\"copy\", offset);
}
fn unused<S, T>(s: S&, n: T) {
    s.phase‹?›(\"copy\", n);
    s.move_by‹?›(0, 1);
    s.note‹?›(\"synced\");
    s.check‹?›(\"synced\", 0);
}
",
        ),
        (
            "store.goose",
            "namespace store;
import pager;
struct Recovery {}
fn phase‹=recovery›(h: Recovery&, label: const u8[:], n: i64) {}
fn move_by(h: Recovery&, x: i64, y: i64) {}
fn note(h: Recovery&, label: const u8[:]) {}
fn check(h: Recovery&, label: const u8[:], n: i64) -> bool { true }
fn recover() { var h = Recovery {}; pager::publish(h, 1); }
",
        ),
        (
            "main.goose",
            "import store;
struct Pause {}
struct ResetCut {}
fn phase‹=pause›(p: Pause&, label: const u8[:], n: i64) {}
fn phase‹=cut›(c: ResetCut&, label: const u8[:], n: i64) {}
fn phase(c: ResetCut&, label: const u8[:], n: i32) {}
fn move_by(p: Pause&, x: i64, y: i64) {}
fn note(p: Pause&, label: const u8[:]) {}
fn check(p: Pause&, label: const u8[:], n: i64) -> bool { false }
fn main() {
    var p = Pause {};
    phase‹pause›(p, \"backfilled\", 0);
    pager::publish(p, 1);
    var c = ResetCut {};
    pager::publish(c, 2);
    store::recover();
}
",
        ),
    ]);
}

#[test]
fn generic_slice_comparisons_are_possible_only_for_matching_predicates() {
    check(&[
        (
            "page.goose",
            "namespace page;
struct Proof { tail: u8[4] = [0; 4] }
struct Basic {}
fn agrees‹=basic›(r: Basic&, a: const u8[:], b: const u8[:]) -> bool { a == b }
fn agrees(r: Basic&, a: i64, b: i64) -> bool { a == b }
fn score(r: Basic&, a: const u8[:], b: const u8[:]) -> bool { a == b }
fn verify<R>(reader: R&, proof: const Proof&, first: bool) -> bool {
    var buf: u8[8] = [0; 8];
    let head = if first { buf[..6] } else { buf[2..] };
    reader.agrees‹basic+wide+?basic+?wide›(head[2..], proof.tail[..])
}
fn unused<R, T>(reader: R&, other: T) {
    reader.agrees‹?›(0, 1);
    reader.agrees‹?›(\"a\", other);
    reader.score‹?›(\"a\", \"b\");
}
",
        ),
        (
            "fast.goose",
            "namespace fast;
import page;
struct Wide {}
var wide = Wide {};
fn agrees‹=wide›(r: Wide&, a: const u8[:], b: const u8[:]) -> bool { a == b }
fn agrees(r: Wide&, a: i64, b: i64) -> bool { a == b }
fn score(r: Wide&, a: const u8[:], b: const u8[:]) -> i64 { a.len - b.len }
struct Other {}
fn agrees(r: Other&, a: const i64[:], b: const i64[:]) -> bool { a == b }
",
        ),
        (
            "main.goose",
            "import fast;
fn main() {
    var proof = page::Proof {};
    var reader = page::Basic {};
    print(page::verify(reader, proof, true), page::verify(fast::wide, proof, false));
    print(reader.agrees‹basic›(\"a\", \"b\"), fast::wide.agrees‹wide›(\"a\", \"b\"));
}
",
        ),
    ]);
}

#[test]
fn generic_byte_slice_readers_require_an_exact_index_and_one_result() {
    check(&[
        (
            "source.goose",
            "namespace source;
struct Plain {}
fn piece‹=plain›(p: Plain&, n: i64) -> const u8[:] { \"one\" }
fn piece(p: Plain&, flag: bool) -> const u8[:] { \"two\" }
fn probe(p: Plain&, n: i64) -> const u8[:], bool { return \"\", false; }
fn scan<R>(r: R&, n: i64) {
    print(r.piece‹plain+packed+?plain+?packed›(0), r.piece‹plain+packed+?plain+?packed›(n));
}
fn unused<R, T>(r: R&, x: T) {
    r.piece‹?›(x);
    r.piece‹?›(true);
    r.probe‹?›(0);
}
",
        ),
        (
            "archive.goose",
            "namespace archive;
import source;
struct Packed {}
fn piece‹=packed›(p: Packed&, n: i64) -> const u8[:] { \"three\" }
fn piece(p: Packed&, n: i32) -> i64 { 0 }
fn piece(p: Packed&, flag: bool) -> const u8[:] { \"four\" }
fn probe(p: Packed&, n: i64) -> const u8[:], bool { return \"\", false; }
fn forward(p: Packed&) { source::scan(p, 2); }
",
        ),
        (
            "main.goose",
            "import archive;
fn main() {
    var p = source::Plain {};
    var a = archive::Packed {};
    source::scan(p, 1);
    archive::forward(a);
    print(p.piece‹plain›(0), a.piece‹packed›(1));
}
",
        ),
    ]);
}

#[test]
fn an_unannotated_parameter_dispatches_across_visible_nominal_overloads() {
    check(&[
        (
            "base.goose",
            "namespace net;
struct Plain {}
fn receive‹=plain›(p: Plain&, k: i64) {}
fn limited(p: Plain&) {}
fn drive(p‹=p›) {
    fn read<T>(state: T) { receive‹plain+stream+pair›(p‹p›, 1); }
    fn drain() { receive‹plain+stream+pair›(p‹p›, 2); }
    read(true); drain();
}
fn start() { var p = Plain {}; drive(p); }
fn unused(p, k) { receive‹?›(p, k); limited‹?›(p); }
",
        ),
        (
            "extra.goose",
            "namespace net;
import base;
struct Stream<C> { conn: C }
struct Pair<C, S> { stream: Stream<C>&, state: S }
fn limited(s: Stream<bool>&) {}
fn receive‹=stream›<C>(s: Stream<C>&, k: i64) {}
fn receive‹=pair›<C, S>(p: Pair<C, S>&, k: i64) { receive‹stream›(p.stream, k); }
fn both() {
    var s = Stream<bool> { conn: true };
    var p = Pair<bool, i64> { stream: s, state: 0 };
    drive(s); drive(p);
}
",
        ),
        ("one.goose", "import base;\nfn main() { net::start(); }\n"),
        ("two.goose", "import extra;\nfn main() { net::both(); }\n"),
    ]);
}

#[test]
fn generic_dispatch_accepts_a_shared_array_to_slice_conversion() {
    check(&[(
        "main.goose",
        "struct Plain {}
struct Stream<C> { conn: C }
struct Pair<C, S> { stream: Stream<C>&, state: S }
fn read‹=plain›(p: Plain&, k: i32, bytes: const u8[:]) {}
fn read‹=stream›<C>(s: Stream<C>&, k: i32, bytes: const u8[:]) {}
fn read‹=pair›<C, S>(p: Pair<C, S>&, k: i32, bytes: const u8[:]) { read‹stream›(p.stream, k, bytes); }
fn drive(p, k: i32) {
    var wire: u8[>..] = [];
    fn poll() {
        read‹plain+stream+pair›(p, k, \"\");
        read‹plain+stream+pair›(p, k, wire);
        read‹?›(p, k, []);
        read‹?›(p, 1, wire);
        read‹?›(p, 1 as u8, wire);
    }
    poll();
}
fn main() {
    var s = Stream<bool> { conn: true };
    var wire: u8[>..] = [];
    drive(s, 0);
    read‹stream›(s, 0, wire);
}
",
    )]);
}

/// A package may import `slot_pool`'s global `take`, but it cannot join `http::take`.
#[test]
fn a_hidden_overload_does_not_block_an_array_to_slice_conversion() {
    check(&[
        (
            "main.goose",
            "import client;
import tls from \"github.com/someone/tls@v1\";
fn take(s: http::Session&, buf: u8[:]) {}
fn main() {
    var s = http::Session {};
    var buf: u8[4] = [0; 4];
    take‹?›(s, buf);
}
",
        ),
        (
            "client.goose",
            "namespace http;
struct Session {}
struct Client { session: Session }
fn take‹=read›(s: Session&, buf: u8[:]) {}
fn take(w: Client&, buf: u8[:]) {}
fn take(w: Client&, buf: u8[4]) {}
fn exchange(s: Session&, w: Client&) {
    var buf: u8[4] = [0; 4];
    take‹read›(s, buf);
    take‹read›(w.session, buf);
    take‹read›(w.session, buf[..2]);
    take‹?›(w, buf); // The competing fixed length is not tracked.
}
fn ring() {
    fn take‹=local›(c: i64, id: i64, data: const u8[:], n: i64) {}
    take‹local›(1, 2, \"\", 0);
}
",
        ),
    ]);
}

#[test]
fn a_forwarded_generic_reference_can_match_before_a_builtin() {
    check(&[
        (
            "process.goose",
            "namespace terminal;
struct Ticket { ok: bool }
struct A { active‹=a›: bool }
struct B { active‹=b›: bool }
fn suspend‹=suspend›<S>(s: S&) -> Ticket { return Ticket { true }; }
fn resume‹=ticket›<T>(s: T&, t: Ticket) -> bool { return s.active‹a+?a› && t.ok; }
fn resume‹=flag›<T>(s: T&, flag: bool) -> bool { return s.active‹b+?b› && flag; }
fn run<S>(s: S&) -> bool {
    let t = suspend‹suspend›(s);
    return resume‹ticket›(s, t);
}
fn unused<S, U>(s: S&, other: U, unknown, t: Ticket) {
    resume‹?›(s, other);
    resume‹?›(unknown, t);
    resume‹?›(other, t);
    resume‹?›<A>(s, t);
    s.resume‹?›(t);
    let copy = s;
    resume‹?›(copy, t);
    let s = missing();
    resume‹?›(s, t);
}
",
        ),
        (
            "main.goose",
            "import process;
fn main() {
    var a = terminal::A { true };
    var b = terminal::B { true };
    print(terminal::run(a), terminal::resume‹flag›(b, true));
}
",
        ),
    ]);
}

#[test]
fn a_forwarded_call_can_reach_a_builtin_in_only_one_program() {
    check(&[
        (
            "shared.goose",
            "struct Ticket {}\nfn run<S>(s: S&, t: Ticket) { resume‹?›(s, t); resume‹!›(s); }\n",
        ),
        ("extra.goose", "fn resume<T>(s: T&, t: Ticket) {}\n"),
        ("one.goose", "import shared;\nimport extra;\nfn main() {}\n"),
        ("two.goose", "import shared;\nfn main() {}\n"),
    ]);
}

#[test]
fn a_builtin_rival_keeps_competing_or_constrained_generic_matches_open() {
    check(&[(
        "main.goose",
        "struct Ticket {}
struct Session {}
fn resume‹=generic›<T>(s: T&, t: Ticket) {}
fn resume‹=specific›(s: Session&, t: Ticket) {}
fn take<T>(s: T&, other: T, t: Ticket) {}
fn replace<T>(s: T&, n: f64, t: Ticket) {}
fn unused<S>(s: S&, t: Ticket) {
    resume‹?›(s, t);
    take‹?›(s, t, t);
    replace‹?›(s, 1, t);
}
coro fn count() yield i64 { yield 1; }
fn main() {
    var s = Session {};
    var t = Ticket {};
    resume‹specific›(s, t);
    resume‹generic›(t, t);
    var frame = count {};
    let value, more = resume‹!›(frame);
}
",
    )]);
}

#[test]
fn overloads_are_chosen_by_the_types_of_the_arguments() {
    check(&[(
        "main.goose",
        "struct Cat { age‹=cat_age›: i64 }
struct Dog { age‹=dog_age›: i64 }
fn name‹=cat›(c: Cat&) -> i64 { c.age‹cat_age› }
fn name‹=dog›(d: Dog&) -> i64 { d.age‹dog_age› }
fn name‹=number›(n: i64) -> i64 { n }
fn name‹=any›<T>(x: T, times: i64) -> i64 { times }
fn scale‹=whole›(x: i64, by: i64 = 2) -> i64 { x * by }
fn scale‹=real›(x: f64) -> f64 { x }
fn young(x) -> i64 { name‹?›(x) + x.age‹?› }
fn main() {
    let cat = Cat { age‹cat_age›: 1 };
    let dog = Dog { age‹dog_age›: 2 };
    print(name‹cat›(cat), name‹dog›(dog), cat.name‹cat›(), dog.name‹dog›(), name‹number›(1));
    print(name‹any›(cat, 1), name‹any›(1.5, 2), cat.name‹any›(3));
    print(scale‹whole›(1), scale‹whole›(1, 3), scale‹real›(1.5), young(cat));
    print(\"/*\", /* outer /* inner */ */ scale‹whole›(2));
}
",
    )]);
}

#[test]
fn a_literal_keeps_the_type_arguments_of_its_alias() {
    check(&[
        (
            "counts.goose",
            "namespace counts;
struct Box<T> { value‹=value›: T }
type Counter‹=Counter› = Box<i32>;
fn visit‹=generic›<S, H>(fresh: S) { H(); }
fn visit‹=counter›<H>(counter: Counter&) { H(); }
",
        ),
        (
            "main.goose",
            "import counts;
fn main() {
    var empty = counts::Counter‹Counter› { .. };
    counts::visit‹counter›(empty) { print(0); };
    var one = counts::Counter { value‹value›: 1 };
    counts::visit‹counter›(one) { print(1); };
    var other = counts::Box { value: true };
    counts::visit‹generic›(other) { print(2); };
}
",
        ),
    ]);
}

#[test]
fn passing_a_project_overload_set_references_only_visible_functions() {
    check(&[
        (
            "main.goose",
            "import std‹@std.goose›;
fn bump‹=integer›(x: i64) -> i64 { x + 1 }
fn bump‹=real›(x: f64) -> f64 { x + 0.5 }
fn bump‹=text›(s: u8[:]) -> i64 { s.len }
fn twice‹=twice›<F‹=callback›>(x: i64) -> i64 { F‹callback›(F‹callback›(x)) }
fn each_sorted‹=each›<F>(xs: i64[:]) { F(xs); }
fn main() {
    print(twice‹twice›(1, bump‹integer+real+text›), bump‹integer›(1));
    var xs = [3, 1, 2];
    each_sorted‹each›(xs, sort‹plain+by›);
    let bump‹=local› = 0;
    print(bump‹local›, twice(2, ::bump‹integer+real+text›));
}
",
        ),
        (
            "std.goose",
            "fn sort‹=plain›<T>(xs: T[:]) {}\nfn sort‹=by›<T, F>(xs: T[:]) {}\n",
        ),
        (
            "other.goose",
            "fn main() {}\nfn bump(x: bool) {}\nfn sort(x: i64) {}\n",
        ),
    ]);
}

#[test]
fn a_passed_overload_set_must_be_complete_and_agree_across_programs() {
    let shared = (
        "shared.goose",
        "fn bump(x: i64) -> i64 { x + 1 }
fn bump(x: f64) -> f64 { x + 0.5 }
fn apply<F>(x: i64) -> i64 { F(x) }
fn run() { print(apply(1, bump‹?›)); }
",
    );
    let extra = ("extra.goose", "fn bump(s: u8[:]) -> i64 { s.len }\n");
    // Without a main, the caller could import the extra overload.
    check(&[shared, extra]);
    check(&[
        shared,
        extra,
        ("one.goose", "import shared;\nfn main() { run(); }\n"),
        (
            "two.goose",
            "import shared;\nimport extra;\nfn main() { run(); }\n",
        ),
    ]);
}

#[test]
fn a_passed_set_with_bundled_overloads_is_outside_or_open() {
    check(&[(
        "main.goose",
        "import std‹!›;
fn max(x: i64) -> i64 { x }
fn each_sorted<F>(xs: i64[:]) { F(xs); }
fn main() {
    var xs = [3, 1, 2];
    each_sorted(xs, sort‹!›);
    print(fold(xs, 0, max‹?›));
}
",
    )]);
}

#[test]
fn callback_parameters_keep_their_result_positions_for_overloads() {
    check(&[(
        "main.goose",
        "struct Form { amount: f64 }
fn read(form: Form&) -> f64, bool { return form.amount, true; }
fn require<F>(form: Form&) { let v, ok = form.read(); if ok { F(v); } }
fn inspect<F>(form: Form&) { let v, ok = form.read(); F(ok, v); }
fn both<F>(form: Form&) { let v, ok = form.read(); F(v); F(ok); }
fn set‹=text›(form: Form&, key: const u8[:], value: const u8[:]) {}
fn set‹=real›(form: Form&, key: const u8[:], value: f64) {}
fn set‹=flag›(form: Form&, key: const u8[:], value: bool) {}
fn main() {
    var form = Form { amount: 1.0 };
    form.require() { price =>
        form.inspect() { valid, ratio =>
            form.set‹real›(\"price\", price);
            form.set‹real›(\"ratio\", ratio);
            form.set‹flag›(\"valid\", valid);
        };
    };
    form.both() { value => form.set‹?›(\"either\", value); };
}
",
    )]);
}

#[test]
fn callbacks_receive_elements_of_module_arrays_unless_a_local_shadows_them() {
    check(&[
        (
            "scene.goose",
            "namespace scene;
struct Event { kind‹=kind›: u32, entity‹=entity›: u32 }
var queue: Event[..] = [..8];
fn each‹=each›<F>() { for i in queue.len { F(queue[i]); } }
fn first‹=first›<F>(queue) { F(queue[0]); }
",
        ),
        (
            "main.goose",
            "import scene;
struct Other { kind: u32, entity: u32 }
fn run<F>() { F(); }
fn main() {
    run() {
        scene::each‹each›() { ev‹=ev› => print(ev‹ev›.kind‹kind›, ev‹ev›.entity‹entity›); };
    };
    let others = [Other { kind: 1, entity: 2 }];
    scene::first‹first›(others) { ev => print(ev.kind‹?›); };
}
",
        ),
    ]);
}

#[test]
fn forwarded_callbacks_use_the_local_visible_at_each_call() {
    check(&[
        (
            "form.goose",
            "namespace form;
enum Part { Head‹=head› { fields‹=fields›: i64 }, Data‹=data› { bytes‹=bytes›: i64 }, End }
enum Other { Head { fields: i64 }, Data { bytes: i64 }, End }
fn each_part‹=each›<F>(flag: bool) {
    if flag { read_parts‹read›(flag) { part => F(part); }; }
    read_parts‹read›(false) { part => let part = part; F(part); };
}
fn read_parts‹=read›<F>(flag: bool) {
    if flag { let p: Part = Part.Head { fields: 1 }; F(p); }
    if !flag { let p: Part = Part.Data { bytes: 2 }; F(p); }
    let end: Part = Part.End;
    { var p = 0; let end = p; print(end); }
    F(end);
}
fn mixed<F>() {
    let p: Part = Part.End;
    { let p: Other = Other.End; F(p); }
    F(p);
}
fn shadowed<F>() {
    fn read_parts<G>(flag: bool) { let p: Other = Other.End; G(p); }
    read_parts(true) { part => F(part); };
}
",
        ),
        (
            "main.goose",
            "import form;
fn main() {
    form::each_part‹each›(true) { part =>
        match part {
            Head‹head› h => print(h.fields‹fields›),
            Data‹data› d => print(d.bytes‹bytes›),
            End => print(0),
        }
    };
    form::mixed() { part =>
        match part { Head‹?› h => print(h.fields‹?›), _ => print(0) }
    };
    form::shadowed() { part =>
        match part { Data‹?› d => print(d.bytes‹?›), _ => print(0) }
    };
}
",
        ),
    ]);
}

/// Only one program has the exact match for `send(1)`; the other converts to a float.
#[test]
fn a_callback_cannot_inherit_a_type_from_just_one_program() {
    check(&[
        (
            "one.goose",
            "import shared;\nfn main() { run(); }\nfn send<F>(n: i64) { F(true); }\n",
        ),
        (
            "two.goose",
            "import shared;\nfn main() { run(); }\nfn send<F>(n: f64) { F(n); }\n",
        ),
        (
            "shared.goose",
            "fn emit(n: bool) {}\nfn emit(n: f64) {}\nfn run() { send‹?›(1) { x => emit‹?›(x); }; }\n",
        ),
    ]);
}

#[test]
fn callback_results_follow_the_selected_overload_without_typing_the_payload() {
    let files = [
        (
            "api.goose",
            "namespace api;
enum Done<T> { Pending‹=pending›, Ready‹=ready› { value‹=value›: T } }
enum Other { Pending, Ready‹=other› { value‹=foreign›: i64 } }
fn take(x: i64) {}
fn take(x: bool) {}
fn drive‹=short›<R, S, Poll, Draw>(s: S, delay: i32 = 10) {
    drive‹long›<R>(s, true, delay, Poll, Draw);
}
fn drive‹=long›<R, S, Poll, Draw>(s: S, flag: bool, delay: i32 = 10) {
    fn step() {
        match Poll() {
            Pending‹pending+?pending› => print(0),
            Ready‹ready+?ready› p‹=p› => take‹?›(p‹p›.value‹value+?value›),
        }
    }
    step();
}
fn ordinary(event: Other) {
    match event { Ready‹other› p => print(p.value‹foreign›), _ => print(0) }
}
",
        ),
        (
            "main.goose",
            "import api;
fn first() -> api::Done<i64> { api::Done<i64>.Pending }
fn second() -> api::Done<bool> { api::Done<bool>.Pending }
fn other() -> api::Other { api::Other.Pending }
fn main() {
    api::drive‹short›<i64>(1, first, other);
    api::drive‹long›<bool>(1, true, second, other);
}
",
        ),
    ];
    check(&files);
    // A caller-only change conflicts with the direct observer through the short overload.
    let (mut texts, _) = read(&files);
    let before = run(&Goose, &texts, None);
    let caller = texts["main.goose"].replace("first, other", "other, other");
    texts.insert("main.goose".into(), caller);
    let next = run(&Goose, &texts, Some(&before));
    let fresh = run(&Goose, &texts, None);
    assert_ne!(before.documents["api.goose"], next.documents["api.goose"]);
    assert_eq!(next.documents, fresh.documents);
    assert_eq!(next.state, fresh.state);
}

#[test]
fn callback_results_require_unambiguous_named_evidence() {
    check(&[(
        "main.goose",
        "enum A { Ready‹=a› { value‹=av›: i64 } }
enum B { Ready‹=b› { value‹=bv›: bool }, Unique { missing: bool } }
fn first() -> A { A.Ready { 1 } }
fn second() -> B { B.Ready { true } }
fn either() -> A { first() }
fn either(n: i64) -> B { second() }
fn hidden() -> A { first() }
let hidden: fn() -> B = second;
fn see‹=flag›<F>(x: bool) { match F() { Ready‹a+?a› p => print(p.value‹av+?av›) } }
fn see‹=int›<F>(x: i64) { match F() { Ready‹b+?b› p => print(p.value‹bv+?bv›), _ => print(0) } }
fn relay<G>() { see‹flag›(true, G); }
fn conflict<F>() { match F() { Ready‹?› p => print(p.value‹?›), _ => print(0) } }
fn ambiguous<F>() { match F() { Ready‹?› p => print(p.value‹?›) } }
fn shadow<F>() { match F() { Ready‹?› p => print(p.value‹?›) } }
fn global<F>() { match F() { Ready‹?› p => print(p.value‹?›), _ => print(0) } }
fn unused<F>() { match F() { Unique‹?› p => print(p.missing‹?›) } }
let ONE‹=one›: i64 = 1;
fn number() -> i64 { 1 }
fn numeric<F>() { match F() { ONE‹one› => print(1), _ => print(0) } }
fn main() {
    relay(first); see‹int›(1, second);
    conflict(first); conflict(second);
    ambiguous(first); ambiguous(either);
    { let first = second; shadow(first); }
    global(hidden);
    numeric(number);
}
",
    )]);
}

#[test]
fn callback_arms_use_declared_results_of_local_and_forwarded_functions() {
    let files = [
        (
            "api.goose",
            "enum Action { Wait‹=wait›, Quit‹=quit›, Fail‹=fail› }
enum Mode { Off, Quit‹=mode› }
fn run<Poll, Update>() {
    match Poll(1, 2) { Wait‹wait+?wait› => {}, Quit‹quit+?quit› => {}, Fail‹fail+?fail› => {} }
    match Update(1, 2, 3, 4) { Quit‹quit+?quit› => {}, Fail‹fail+?fail› => {}, Wait‹wait+?wait› => {} }
    print(Mode.Quit‹mode›);
}
fn relay<U>() {
    fn idle(x: i64, y: i64) -> Action { Action.Wait‹wait› }
    run(idle, U);
}
fn typed(action: Action) { match action { Wait‹wait› => {}, Quit‹quit› => {}, Fail‹fail› => {} } }
",
        ),
        (
            "main.goose",
            "import api;
fn update(a: i64, b: i64, c: i64, d: i64) -> Action { Action.Quit‹quit› }
fn main() { relay(update); }
",
        ),
    ];
    check(&files);
    let (mut texts, _) = read(&files);
    let before = run(&Goose, &texts, None);
    let caller = texts["main.goose"].replace("Action", "Mode");
    texts.insert("main.goose".into(), caller);
    let changed = run(&Goose, &texts, Some(&before));
    let fresh = run(&Goose, &texts, None);
    assert_ne!(
        before.documents["api.goose"],
        changed.documents["api.goose"]
    );
    assert_eq!(changed.documents, fresh.documents);
    assert_eq!(changed.state, fresh.state);
}

#[test]
fn callback_arms_reject_partial_shadowed_and_conflicting_evidence() {
    check(&[(
        "main.goose",
        "enum A { Stay, Quit }
enum B { Stay, Quit }
enum Payload { Stay { value: i64 }, Quit }
fn poll(x: i64) -> A { A.Stay }
fn other(x: i64) -> B { B.Stay }
fn data(x: i64) -> Payload { Payload.Quit }
fn partial<F>() {
    match F(1) { Stay‹?› => {}, _ => {} }
    match F(1) { Stay‹?› => {} }
    match F(1) { Stay‹?› => {}, Stay‹?› => {} }
    match F(1, 2) { Stay‹?› => {}, Quit‹?› => {} }
    match F(1) { Stay‹?› => {}, const if same<F, i64> { Quit‹?› => {}, } }
    { let Stay = 1; match F(1) { Stay‹?› => {}, Quit‹?› => {} } }
}
fn payload<F>() { match F(1) { Stay‹?› p => print(p.value‹?›), Quit‹?› => {} } }
fn conflict<F>() { match F(1) { Stay‹?› => {}, Quit‹?› => {} } }
fn unclear<F>() { match F(1) { Stay‹?› => {}, Quit‹?› => {} } }
fn alias<F>() { match F(1) { Stay‹?› => {}, Quit‹?› => {} } }
fn main() {
    partial(poll); payload(data);
    conflict(poll); conflict(other);
    fn read(x: i64) -> A { A.Stay }
    fn read(x: bool) -> B { B.Stay }
    unclear(poll); unclear(read);
    alias(poll); { let poll = other; alias(poll); }
}
",
    )]);
}

#[test]
fn a_call_with_an_enum_means_the_functions_for_all_variants() {
    check(&[(
        "main.goose",
        "enum Shape { Circle‹=Circle› { r‹=r›: f64 }, Square‹=Square› { side‹=side›: f64 }, Point‹=Point› }
fn size‹=circle›(s: Shape.Circle‹Circle›) -> f64 { s.r‹r› }
fn size‹=square›(s: Shape.Square‹Square›) -> f64 { s.side‹side› }
fn size‹=point›(s: Shape.Point‹Point›) -> f64 { 0.0 }
fn width(s: Shape&) -> f64 {
    match s {
        Circle‹Circle› c => c.r‹r› * 2.0,
        Square‹Square› q => q.side‹side›,
        Point‹Point› => 0.0,
    }
}
fn main() {
    let shapes: Shape[2] = [Shape.Circle‹Circle› { r‹r›: 1.0 }, Shape.Point‹Point›];
    for shape in shapes { print(size‹circle+square+point›(shape), width(shape)); }
    print(size‹square›(Shape.Square { side: 1.0 }));
}
",
    )]);
}

#[test]
fn matches_on_generic_fields_use_enum_constraints_on_the_same_binding() {
    check(&[
        (
            "message.goose",
            "enum BodyReader { Length‹=length› { left‹=body›: i64 }, ChunkData‹=data› { left‹=chunk›: i64 }, Discard }
enum Framing { Length‹=frame› { left‹=framing›: i64 }, Close }
struct Input { body: BodyReader }
struct Output { body: Framing }
struct Client { x: Input }
struct Server { x: Output }
fn read_body‹=read›(n: i64, r: BodyReader&) {}
",
        ),
        (
            "main.goose",
            "import message;
fn answer<C, U>(c: C&, other: U&, drop: bool) {
    let x .= c.x;
    fn settle() -> i64 {
        if drop { x.body = BodyReader.Discard; }
        match x.body { Length‹length› l => l.left‹body›, _ => 0 }
    }
    print(settle());
    read_body‹read›(0, x.body);
    { let x .= other.x; print(match x.body { Length‹?› l => l.left‹?›, _ => 0 }); }
    print(match x.body { ChunkData‹data› d => d.left‹chunk›, _ => 0 });
    let y .= other.x;
    y.body = Framing.Close;
    print(match y.body { Length‹frame› l => l.left‹framing›, _ => 0 });
}
fn conflicting<T>(x: T&) {
    read_body(0, x.body);
    x.body = Framing.Close;
    print(match x.body { Length‹?› l => l.left‹?›, _ => 0 });
}
fn main() {
    var c = Client { x: Input { body: BodyReader.Discard } };
    var other = Server { x: Output { body: Framing.Close } };
    answer(c, other, false);
}
",
        ),
    ]);
}

#[test]
fn a_reference_to_a_captured_alias_identifies_its_fields() {
    check(&[
        (
            "message.goose",
            "struct Stream { dropped‹=dropped›: bool }
struct Exchange<S> { body‹=body›: i64, answered‹=answered›: bool, stream‹=stream›: Stream, state: S }
struct Other { body: i64, answered: bool, stream: Stream, dropped: bool }
struct Client { x: Exchange<i64> }
struct Server { x: Other }
fn refused‹=refused›<S>(x: Exchange<S>&, status: i32) { x.answered‹answered› = true; }
fn refused(x: Other&) {}
",
        ),
        (
            "main.goose",
            "import message;
fn answer<C, U>(c: C&, other: U&) {
    let x‹=x› .= c.x‹?›;
    let copy = x‹x›;
    fn fail(status: i32) {
        if !x‹x›.answered‹answered› { refused‹refused›(x‹x›, status); }
    }
    { let x‹=shadow› .= other.x; print(x‹shadow›.body‹?›); }
    if x.body‹body› == 0 && !x.answered‹answered› && !x.stream‹stream›.dropped‹dropped› { fail(400); }
    x.answered‹answered› = copy.stream‹stream›.dropped‹dropped›;
}
fn main() {}
",
        ),
    ]);
}

#[test]
fn receiver_evidence_requires_an_agreed_reference_in_the_same_specialization() {
    check(&[(
        "main.goose",
        "struct A { value‹=a›: i64 }
struct B { value‹=b›: i64 }
fn first(x: A&) {}
fn second(x: B&) {}
fn choose(x: A&) {}
fn choose(x: B&) {}
fn by_value(x: A) {}
fn run<F>() { F(); }
fn check<T>(x: T&) {
    choose‹?›(x);
    by_value(x);
    run() { first(x); print(x.value‹a›); };
    run() { second(x); print(x.value‹b›); };
    fn nested<U>(n: U) { first(x); }
    const for <N> in [1] { first(x); }
    print(x.value‹?›);
}
fn conflict<T>(x: T&) {
    first(x);
    print(x.value‹?›);
    let alias .= x;
    second(alias);
    first(x);
    print(x.value‹?›);
}
fn main() {}
",
    )]);
}

#[test]
fn a_forwarded_block_parameter_supplies_possible_generic_field_owners() {
    let files = [
        (
            "api.goose",
            "namespace api;
enum Color { Basic, TrueColor }
struct Options { profile‹=profile›: Color = Color.Basic }
struct Presentation { profile‹=other›: Color = Color.Basic }
fn run<T, F: fn(T&) -> bool>() -> bool { var s = T { .. }; F(s) }
fn upgrade<T>(s‹=s›: T&, p: Presentation) -> bool {
    let current = s‹s›.options‹options+?options›.profile‹profile+?profile›;
    s‹s›.options‹options+?options›.profile‹profile+?profile› = Color.TrueColor;
    fn nested<U>(s: U&) { print(s.options‹?›.profile‹?›); }
    return current == p.profile‹other›;
}
fn unused<T>(s: T&) { print(s.options‹?›.profile‹?›); }
",
        ),
        (
            "backend.goose",
            "namespace backend;
import api;
struct Session { options‹=options›: api::Options = api::Options { .. } }
struct Model { options‹=unrelated›: api::Presentation = api::Presentation { .. } }
struct Other { options‹=same›: api::Options = api::Options { .. } }
",
        ),
        (
            "main.goose",
            "import backend;
import missing;
fn main() {
    assert(api::run<backend::Session>() { session =>
        let p = api::Presentation { .. };
        api::upgrade(session, p);
        api::upgrade(session, p) || session.options‹options›.profile‹profile› == api::Color.TrueColor
    });
}
",
        ),
    ];
    check(&files);
    // Only the caller changes. The old possible references must disappear.
    let (mut texts, _) = read(&files);
    let before = run(&Goose, &texts, None);
    texts.insert(
        "main.goose".into(),
        texts["main.goose"].replace("backend::Session", "backend::Model"),
    );
    let next = run(&Goose, &texts, Some(&before));
    let fresh = run(&Goose, &texts, None);
    assert_ne!(before.documents["api.goose"], next.documents["api.goose"]);
    assert_eq!(next.documents, fresh.documents);
    assert_eq!(next.state, fresh.state);
}

#[test]
fn possible_field_owners_follow_only_the_selected_generic_forwarder() {
    let files = [
        (
            "api.goose",
            "namespace api;
struct Decoder { used: bool = false }
fn run<S, Use: fn(S&)>() { var s = S { .. }; Use(s); }
fn drive<S, M, Update, Paint>(s: S&, m: M&, delay: i32 = 500) {
    print(s.options‹?›.size‹?›);
}
fn drive‹=long›<S, M, Update, Paint>(s: S&, m: M&, decoder: Decoder&, delay: i32 = 500) {
    fn idle() {}
    detail‹detail›(m, s, decoder, delay, Update, Paint, idle);
    { let s = m; unrelated(s); }
    fn hidden<U>(x: U&) {}
    hidden(s);
}
fn detail‹=detail›<S, M, Update, Paint, Poll>(model: M&, session: S&, decoder: Decoder&, delay: i32) {
    print(session.options‹options+?options›.interrupts‹interrupts+?interrupts›);
    print(session.options‹options+?options›.size‹size+?size›);
    print(model.options‹?›.size‹?›);
}
fn unrelated<S>(s: S&) { print(s.options‹?›); }
fn hidden<S>(s: S&) { print(s.options‹?›); }
fn unproven<S>(s: S&) { print(s.options‹?›); }
",
        ),
        (
            "backend.goose",
            "namespace backend;
struct Options { interrupts‹=interrupts›: bool = false, size‹=size›: i32 = 0 }
struct Other { interrupts: bool = false, size: i32 = 0 }
struct Session { options‹=options›: Options = Options { .. } }
struct Model { options: Other = Other { .. } }
",
        ),
        (
            "main.goose",
            "import api;
import backend;
fn update() {}
fn paint() {}
fn generic<T>() {
    api::run<T>() { x => api::unproven<backend::Session>(x); };
}
fn main() {
    var decoder = api::Decoder { .. };
    var model = backend::Model { .. };
    api::run<backend::Session>() { session =>
        api::drive‹long›(session, model, decoder, update, paint);
    };
}
",
        ),
    ];
    check(&files);
    let (mut texts, _) = read(&files);
    let before = run(&Goose, &texts, None);
    texts.insert(
        "main.goose".into(),
        texts["main.goose"].replace("run<backend::Session>", "run<backend::Model>"),
    );
    let next = run(&Goose, &texts, Some(&before));
    let fresh = run(&Goose, &texts, None);
    assert_ne!(before.documents["api.goose"], next.documents["api.goose"]);
    assert_eq!(next.documents, fresh.documents);
    assert_eq!(next.state, fresh.state);
}

#[test]
fn typed_wrappers_supply_possible_owners_without_selecting_a_backend() {
    let files = [
        (
            "api.goose",
            "namespace api;
fn show<S>(s: S&) -> bool { return s.active‹first+second+?first+?second›; }
fn unused<S>(s: S&) -> bool { return s.active‹?›; }
",
        ),
        (
            "first.goose",
            "namespace backend;
import api;
struct Session { active‹=first›: bool = false }
fn show(s: Session&) -> bool { return api::show(s); }
fn read(s: Session&) -> bool { return s.active‹first›; }
",
        ),
        (
            "second.goose",
            "namespace backend;
import api;
struct Session { active‹=second›: bool = false }
fn show(s: Session&) -> bool { return api::show(s); }
fn read(s: Session&) -> bool { return s.active‹second›; }
",
        ),
    ];
    check(&files);
    let (mut texts, _) = read(&files);
    let before = run(&Goose, &texts, None);
    texts.insert(
        "second.goose".into(),
        texts["second.goose"].replace("api::show(s)", "api::unused(s)"),
    );
    let next = run(&Goose, &texts, Some(&before));
    let fresh = run(&Goose, &texts, None);
    assert_ne!(before.documents["api.goose"], next.documents["api.goose"]);
    assert_eq!(next.documents, fresh.documents);
    assert_eq!(next.state, fresh.state);
}

#[test]
fn a_reference_to_a_field_fixes_only_the_rest_of_the_chain() {
    check(&[
        (
            "shared.goose",
            "struct Stream { open‹=open›: bool, status‹=status›: i32 }
struct Other { open: bool, status: i32 }
struct Exchange { stream: Stream, fallback: Other, skip: bool }
struct Alternate { stream: Stream, fallback: Stream, skip: bool }
struct Client { x: Exchange }
struct Server { x: Alternate }
fn retire‹=retire›(s: Stream&) {}
fn reset(s: Other&) {}
fn choose(s: Stream&) {}
fn choose(s: Other&) {}
fn active(s: Stream&) -> bool { s.open }
fn by_value(s: Stream) {}
fn run<F>() { F(); }
fn abandon<C>(c: C&) {
    let x .= c.x‹?›;
    let owed = x.stream‹?›.open‹open› && !x.skip‹?›;
    retire‹retire›(x.stream‹?›);
    choose‹?›(x.stream‹?›);
    if owed { print(x.stream‹?›.status‹status›); }
    print(x.fallback‹?›.open‹?›);
    { let x .= c.x; print(x.stream‹?›.open‹?›); }
}
fn conflict<T>(x: T&) {
    retire(x.stream);
    print(x.stream‹?›.open‹?›);
    let alias .= x;
    reset(alias.stream);
    retire(x.stream);
}
fn separate<T>(x: T&) {
    fn nested<U>(u: U) { retire(x.stream); }
    const for <N> in [1] { retire(x.stream); }
    let e = Exchange { const if same<T, Exchange> { skip: active(x.stream), }, .. };
    run() { retire(x.stream); print(x.stream‹?›.open‹open›); };
    by_value(x.stream);
    either‹?›(x.stream);
    print(x.stream‹?›.open‹?›);
}
",
        ),
        (
            "one.goose",
            "import shared;
fn either(s: Stream&) {}
fn main() { var c = Client { .. }; abandon(c); }
",
        ),
        (
            "two.goose",
            "import shared;
fn either(s: Other&) {}
fn main() { var c = Server { .. }; abandon(c); }
",
        ),
    ]);
}

#[test]
fn a_struct_initializer_constrains_only_the_suffix_of_the_same_field_path() {
    check(&[(
        "main.goose",
        "struct Handle { slot‹=handle›: i32 }
struct MailAddress { box‹=box›: Handle, key: bool = false }
struct Stream { later: MailAddress }
struct Exchange { stream: Stream, fallback: Stream }
struct H2Stream { x: Exchange, slot‹=stream›: i64 }
struct OtherHandle { slot‹=other›: i64 }
struct OtherAddress { box: OtherHandle }
struct Peer { x: Peer&, stream: Peer&, fallback: Peer&, later: OtherAddress }
fn key(boxed: bool) -> bool { boxed }
fn answer<C, U>(c‹=c›: C&, other: U&, st: H2Stream&, slot‹=parameter›: i64) {
    print(c.x.stream.later.box.slot‹handle›);
    fn field_block() {
        st.slot‹stream› = slot‹parameter›;
        st.x.stream.later = MailAddress {
            box‹box›: c‹c›.x‹?›.stream‹?›.later‹?›.box‹?›,
            key: key(c.x‹?›.stream‹?›.later‹?›.box‹?›.slot‹handle› >= 0)
        };
        print(c.x.fallback.later.box.slot‹?›);
        { let c‹=shadow› .= other; print(c‹shadow›.x.stream.later.box.slot‹?›); }
    }
    fn separate<T>(v: T) { print(c.x.stream.later.box.slot‹?›); }
}
fn conflict<C>(c: C&) {
    let a = MailAddress { box: c.x.stream.later.box, .. };
    print(c.x.stream.later.box.slot‹?›);
    let alias .= c;
    let b = OtherAddress { box: alias.x.stream.later.box };
    let again = MailAddress { box: c.x.stream.later.box, .. };
}
fn accept(p: Peer&) {}
fn conflicting_prefix<C>(c: C&) {
    accept(c);
    let a = MailAddress { box: c.x.stream.later.box, .. };
    print(c.x.stream.later.box.slot‹?›);
}
fn convert(h: OtherHandle) -> Handle { Handle { slot: h.slot‹other› as i32 } }
fn converted<C>(c: C&) {
    let a = MailAddress { box: convert(c.x.stream.later.box), .. };
    let b = MailAddress { box: c.x.stream.later.box as Handle, .. };
    print(c.x.stream.later.box.slot‹?›);
}
fn main() {}
",
    )]);
}

#[test]
fn case_dispatch_follows_straight_line_assignments_to_the_same_local() {
    check(&[(
        "main.goose",
        "enum Opt<T> { Some { v: T }, None }
fn get‹=some›(o: Opt<i64>.Some) -> i64 { o.v }
fn get‹=none›(o: Opt<i64>.None) -> i64 { -1 }
fn run(flag: bool, other: Opt<i64>) {
    let some = Opt<i64>.Some { v: 5 };
    var o‹=outer›: Opt<i64> = some;
    let got = get‹some›(o‹outer›);
    o‹outer› = Opt<i64>.None {};
    print(got, \" \", get‹none›(o‹outer›));
    if flag {
        var o‹=inner›: Opt<i64> = Opt<i64>.None {};
        o‹inner› = some;
        print(o‹inner›.get‹some›());
    }
    print(get‹none›(o‹outer›));
    o = other;
    print(get‹some+none›(o));
    o = some;
    print(get‹some›(o));
    if flag { o = Opt<i64>.None {}; }
    print(get‹some+none›(o));
    var repeated: Opt<i64> = some;
    while get‹some+none›(repeated) > 0 { repeated = Opt<i64>.None {}; }
}
fn main() { run(true, Opt<i64>.None {}); }
",
    )]);
}

#[test]
fn tags_refine_only_case_dispatch_and_not_after_a_possible_borrow() {
    check(&[(
        "main.goose",
        "enum Opt<T> { Some { v: T }, None }
fn get‹=some›(n: i64, o: Opt<i64>.Some) -> i64 { o.v }
fn get‹=none›(n: i64, o: Opt<i64>.None) -> i64 { n }
fn get(n: i64, o: Opt<bool>.Some) -> i64 { 1 }
fn get(n: i64, o: Opt<bool>.None) -> i64 { 0 }
fn inspect‹=whole›(o: Opt<i64>) {}
fn inspect(o: Opt<i64>.None) {}
fn change(o: Opt<i64>&) { o = Opt<i64>.None {}; }
fn main() {
    let a: Opt<i64> = Opt<i64>.None {};
    inspect‹whole›(a);
    var b: Opt<i64> = Opt<i64>.Some { v: 1 };
    print(get‹some›(0, b));
    change(b);
    print(get‹some+none›(0, b));
}
",
    )]);
}

#[test]
fn functions_of_the_library_and_the_language_are_outside() {
    check(&[(
        "main.goose",
        "import std‹!›;
struct Limits { high‹=high›: i64 }
fn max‹=max›(l: Limits&, n: i64) -> i64 { max‹!›(l.high‹high›, n) }
fn main() {
    let limits = Limits { high: 3 };
    var list: i64[>..] = [];
    list.push‹!›(max‹max›(limits, 4));
    print‹!›(max‹!›(1, 2), limits.max‹max›(3), list.len‹!›, list[0].max‹!›(5));
}
",
    )]);
}

#[test]
fn a_function_does_not_replace_one_of_the_language_for_lists() {
    check(&[(
        "main.goose",
        "struct Queue { len‹=len›: i64, items‹=items›: i64[>..] }
fn clear‹=clear›(q: Queue&) { q.items‹items›.clear‹!›(); q.len‹len› = q.items.len‹!›; }
fn push‹=push›(q: Queue&, item: i64) { q.items‹items›.push‹!›(item); q.len‹len› += 1; }
fn fill<T>(list: T[>..]&, item: T) { list.clear‹!›(); list.push‹!›(item); print(list.len‹!›); }
fn main() {
    var q = Queue { len: 0, items: [] };
    q.push‹push›(1);
    q.items‹items›.clear‹!›();
    q.clear‹clear›();
    fill(q.items, 2);
    print(\"abc\".len‹!›, q.len‹len›);
}
",
    )]);
}

// --- Types of values ---

#[test]
fn fields_are_found_through_calls_loops_and_blocks() {
    check(&[(
        "main.goose",
        "struct Point { x‹=x›: i64 }
struct Line { x‹=line_x›: i64, start‹=start›: Point, ends‹=ends›: Point[2] }
struct Pair<A, B> { one‹=one›: A, two‹=two›: B }
type Dot = Point;
fn origin() -> Point { Point { x: 0 } }
fn found(l: Line&) -> Point, bool { return l.start, true; }
fn each_end<F>(line: Line&) { for p in line.ends { F(p.x‹x›, p); } }
fn main() {
    let line = Line { x‹line_x›: 1, start‹start›: origin(), ends‹ends›: [origin(), Dot { x‹x›: 2 }] };
    print(line.x‹line_x›, line.start‹start›.x‹x›, line.ends‹ends›[1].x‹x›, origin().x‹x›);
    for p in line.ends { print(p.x‹x›); }
    for p in line.ends[0..1] { print(p.x‹x›); }
    each_end(line) { n, p => print(n, p.x‹x›); };
    let end, is_there = found(line);
    let chosen = if is_there { end } else { line.start };
    print(end.x‹x›, chosen.x‹x›);
    let pair = Pair { one: line.start, two: Pair { one: 1, two: end } };
    print(pair.one‹one›.x‹x›, pair.two‹two›.two‹two›.x‹x›);
}
",
    )]);
}

#[test]
fn compile_time_loops_declare_names_for_fields_and_types() {
    check(&[(
        "main.goose",
        "struct Pair { First‹=literal›: i64, Second: i64 }
enum Pick<T> { First‹=first›, Other‹=other› { value: T } }
fn main() {
    let pair = Pair { First: 1, Second: 2 };
    const for <Name‹=Name›, First‹=field›> in fields<Pair> {
        let pick: Pick<i64> = Pick<i64>.First‹first›;
        match pick {
            First‹first› => print(Name‹Name›, pair.First‹field›),
            Other‹other› item => print(item.value),
        }
        match pick {
            const for <Label, First‹=variant›> in variants<Pick<i64>> {
                First‹variant› v => print(Label, v, pair.First‹literal›),
            }
        }
        let First‹=local› = pair.First‹field›;
        print(First‹local›, pair.First‹literal›);
    }
}
",
    )]);
}

// --- Scopes ---

#[test]
fn inner_names_hide_outer_ones_after_their_declaration() {
    check(&[(
        "main.goose",
        "let step‹=global› = 10;
fn grow(n‹=n›: i64, by: i64 = step‹global›) -> i64 { n‹n› + by }
fn main() {
    let step‹=outer› = step‹global› + 1;
    { let step‹=inner› = step‹outer› + 1; print(step‹inner›); }
    for step‹=each› in step‹outer› { print(step‹each›); }
    print(step‹outer›, grow(1));
}
",
    )]);
}

#[test]
fn local_names_are_visible_to_later_initializers_but_not_their_own() {
    check(&[(
        "main.goose",
        "struct Point { x‹=x›: i64 }
fn pair(n: i64) -> i64, Point { return n, Point { x: n }; }
fn main() {
    const for <C‹=outer›> in [99] {
        let first = C‹outer›;
        let C‹=local›, second‹=second› = 1, C‹local›;
        print(first, C‹local›, second‹second›);
        { let C‹=inner›, copy = C‹local›, C‹inner›; print(C‹inner›, copy); }
        { let C‹=result›, point = pair(C‹local›); print(C‹result›, point.x‹x›); }
    }
}
",
    )]);
}

#[test]
fn nested_functions_see_each_other_and_hide_those_outside() {
    check(&[(
        "main.goose",
        "fn parse‹=top›(n: i64) -> i64 { n }
fn main() {
    print(parse‹top›(1));
    recursive fn odd‹=odd›(n: i64) -> bool { if n == 0 { false } else { even‹even›(n - 1) } }
    recursive fn even‹=even›(n: i64) -> bool { if n == 0 { true } else { odd‹odd›(n - 1) } }
    print(odd‹odd›(3));
    fn parse‹=one›(n: i64) -> i64 { n + 1 }
    fn parse‹=two›(x: f64) -> f64 { x }
    print(parse‹one›(1), parse‹two›(1.5));
}
",
    )]);
}

#[test]
fn only_visible_functions_inside_a_const_for_hide_its_binding() {
    check(&[(
        "main.goose",
        "fn apply<F>() -> i64 { F() }
fn main() {
    const for <g‹=binding›> in [10] {
        let before = g‹binding›;
        fn f() -> i64 { g‹sibling›() }
        fn pass() -> i64 { apply(g‹sibling›) }
        const for <g‹=inner›> in [20] {
            fn capture() -> i64 { g‹inner› }
            print(capture());
        }
        fn g‹=sibling›() -> i64 { 42 }
        fn read(g‹=parameter›: i64) -> i64 { g‹parameter› }
        fn local() -> i64 { let g‹=local› = 3; g‹local› }
        print(before, f(), pass(), g‹sibling›(), read(2), local());
    }
    fn g‹=outer›() -> i64 { 0 }
    print(g‹outer›());
}
",
    )]);
}

#[test]
fn nested_functions_see_the_nearest_shadow_at_their_declaration() {
    check(&[(
        "main.goose",
        "fn main() {
    fn before() -> i64 { g‹first›() }
    fn g‹=first›() -> i64 { 1 }
    fn f() -> i64 { g‹first›() * 10 }
    print(before(), g‹first›());
    if true { fn g‹=inner›() -> i64 { 2 } print(f(), g‹inner›()); }
    fn g‹=last›() -> i64 { 3 }
    fn after() -> i64 { g‹last›() }
    print(f(), after(), g‹last›());
}
",
    )]);
}

#[test]
fn a_nested_shadow_replaces_only_its_own_overload() {
    check(&[(
        "main.goose",
        "fn apply<F>(n: i64) -> i64 { F(n) }
fn main() {
    fn pick‹=integer›(n: i64) -> i64 { n }
    fn run(n: i64) {
        print(n.pick‹integer›(), pick‹flag›(true), pick‹generic›(1.5));
        print(apply(n, pick‹integer+flag+generic›));
    }
    fn pick‹=flag›(b: bool) -> i64 { 1 }
    fn pick‹=later›(x: i64) -> i64 { x + 1 }
    fn pick‹=generic›<T>(x: T) -> i64 { 0 }
    run(1);
    print(pick‹later›(1));
}
",
    )]);
}

#[test]
fn passing_a_nested_overload_set_references_only_visible_functions() {
    check(&[(
        "main.goose",
        "fn note‹=top›(x: i64) {}
fn main() {
    note‹top›(0);
    fn note‹=outer›(x: i64) {}
    {
        fn note‹=integer›(x: i64) {}
        fn note‹=text›(s: u8[:]) {}
        fn note‹=real›(x: f64) {}
        fn apply‹=apply›<F‹=callback›>(a: i64, s: u8[:]) { F‹callback›(a); F‹callback›(s); }
        apply‹apply›(7, \"\", note‹integer+text+real›);
        note‹integer›(1);
    }
    note‹outer›(2);
}
",
    )]);
}

#[test]
fn a_block_that_gets_nothing_has_no_it() {
    check(&[(
        "main.goose",
        "fn twice<F>() { F(); F(); }
fn each<F>(n: i64) { for i in n { F(i); } }
fn main() {
    var it‹=it› = 1;
    twice() { it‹it› += 1; };
    each(3) { print(it‹implicit›); };
    each(3) { n‹=n› => print(n‹n›, it‹it›); };
    unknown() { print(it‹?›); };
}
",
    )]);
}

// --- Broken code ---

#[test]
fn names_that_broken_code_could_declare_are_open() {
    check(&[
        (
            "main.goose",
            "import shapes;
fn main() { edge‹edge›(); area‹?›(1); limit‹?›(); print(MOST‹?›, most‹!›); nobody‹!›(); }
",
        ),
        (
            "shapes.goose",
            "fn edge‹=edge›() { below‹below›(); area‹?›(1); }
fn below‹=below›() {}
fn area width: i64) -> i64 {
    let limit = max(width, 8);
    return limit;
}
fn far(n: i64) -> bool {
    if n < 0 { return false; }
    for i in 3 * n { list.push(Row { .. })); }
    return true;
}
const MOST: i64 = 1;
fn last() { below‹below›(); }
",
        ),
    ]);
}

#[test]
fn a_missing_brace_does_not_take_the_functions_after_it() {
    check(&[
        (
            "main.goose",
            "import shapes;\nfn main() { edge‹edge›(); area‹?›(1); last‹last›(2); limit‹?›(); }\n",
        ),
        (
            "shapes.goose",
            "fn edge‹=edge›() {}
fn area width: i64) {
    let limit = max(width, 8);
    if limit > 8 { print(limit);
}
fn last‹=last›(n‹=n›: i64) { let width‹=width› = n‹n›; edge‹edge›(); print(n‹n›, width‹width›); }
",
        ),
    ]);
}

/// The parser nests the second function in the first; their locals must stay separate.
#[test]
fn a_function_in_broken_code_has_its_own_variables() {
    check(&[(
        "main.goose",
        "struct Row { width‹=width›: i64 }
fn main() {}
fn draw(row‹=row›: Row&, end: i64, sizes: const i64[:]) {
    var x = row‹row›.width;
    for i in sizes.len {
        if x = end { break; }
        let step = if i == end { row.width } else { end };
        for part in [row.width, sizes[i], row.width] {
            if x < end { print(part); }
            print(row.width, part);
        }
        if i < end { print(i); }
    }
}
fn wide(row: Row&, end: i64) {
    print(row‹?›.width);
}
",
    )]);
}

/// Recovery misclassifies `fn` as an identifier.
#[test]
fn a_function_after_one_that_ends_too_early_has_its_own_variables() {
    check(&[(
        "main.goose",
        "struct Row { width: i64, height: i64 }
fn main() {}
fn copy(row‹=row›: Row&, kind‹=kind›: i64) -> Row {
    if kind == 1  return Row { width: 1, height: 1 }; }
    if kind == 2 { return Row { width: 2, height: 2 }; }
}
struct Cell { text: const u8[:], lines: const i64[:], out: i64[>..]&, width: i64 = 0, height: i64 = 0 }
fn wide(cell: Cell&, row: Row&, start: i64, end: i64, kind: i64) {
    print(row‹?›.width);
}
fn high(cell: Cell&, start: i64, text: const u8[:], end: i64) {}
",
    )]);
}

/// Recovery treats `inclusive` as part of `row`'s return type and drops `inner`'s body.
#[test]
fn names_after_a_function_that_the_parser_did_not_see_are_open() {
    check(&[
        (
            "main.goose",
            "fn main() {}
fn row(all: const i64[:], i: i64, j: i64) -> bool
    return i >= 0 && i < all.len && all[j] != 0;
}
fn inclusive(all: const i64[:], i: i64) -> bool {
    return i‹?› >= 0 && i <= all.len && all‹?›[i‹?›] != 0;
}
",
        ),
        (
            "other.goose",
            "fn main() {}
fn outer(first‹=first›: i64) {
    print(first‹first›);
    fn inner(first: i64) - i64 { return first‹?›; }
}
",
        ),
    ]);
}

/// Missing colons make field names look like the built-ins `copy` and `free`.
#[test]
fn names_next_to_something_that_is_missing_are_open() {
    check(&[(
        "main.goose",
        "struct Row { width: i64, kind: i64 }
fn main() {}
fn draw(row const Row‹?›&, end‹=end›: i64) { print(end‹end›); }
fn read(width‹=width›: i64, kind‹=kind›: i64) -> Row {
    print(kind‹kind›);
    return Row { width width‹?›, kind: kind‹kind› };
}
struct Text { size: i64, copy: const u8[:], free: u8 }
fn write() -> Text { return Text { size: 1, copy‹?› \"a\", free: 'b' }; }
fn clear() -> Text { return Text { free‹?› 'b' }; }
",
    )]);
}

/// A malformed project overload cannot justify falling back to built-in `take`.
#[test]
fn calls_do_not_choose_by_parameters_that_are_broken() {
    check(&[
        (
            "main.goose",
            "import shapes;\nfn main() { take‹?›(1, 2, 3); edge‹edge›(1); }\n",
        ),
        (
            "shapes.goose",
            "fn take(list: const i64[:] row: i64, by: i64) {}
fn edge‹=edge›(n: i64) { take‹?›(1, 2, 3); }
",
        ),
    ]);
}

/// A misplaced brace hides the `Circle` overload inside another function.
#[test]
fn a_function_for_a_variant_can_be_lost() {
    check(&[
        (
            "main.goose",
            "import circles;
enum Shape { Square, Circle, Dot }
fn draw(shape: Shape.Square) {}
fn draw(shape: Shape.Dot) {}
fn main() { let shape: Shape = Shape.Dot; draw‹?›(shape); }
",
        ),
        (
            "circles.goose",
            "fn first(n: i64) { if n > 1 {{ print(n); } }
fn ::draw(shape: Shape.Circle) {}
",
        ),
    ]);
}

/// A missing brace makes the namespace's `size` look local to the preceding function.
#[test]
fn a_function_that_seems_to_be_in_another_one_still_hides_others() {
    check(&[
        (
            "main.goose",
            "import shapes;
import lines;
fn main() { shapes::draw(); print(size‹size›(1)); }
fn size‹=size›(n: i64) -> i64 { 1 }
",
        ),
        (
            "shapes.goose",
            "namespace shapes;
fn draw() { if limit‹limit›() > 1 { print(limit()); }
fn size(n: i64) -> i64 { 2 }
",
        ),
        (
            "lines.goose",
            "namespace shapes;
fn limit‹=limit›() -> i64 { size‹?›(1) }
",
        ),
    ]);
}

/// A damaged `Tree.Node` does not make `List.Node` unique.
#[test]
fn members_of_a_broken_type_are_not_ruled_out() {
    check(&[(
        "main.goose",
        "enum List‹=list› { Leaf, Node‹=node› { next‹=next›: List& } }
enum Tree { Leaf, Node next: Tree&<u32 in trees> } }
var trees: Tree[>..] = [];
fn main() {}
fn size(list: List&) -> i64 { 1 }
fn size(tree: Tree&) -> i64 {
    match tree { Node‹?› node => size‹?›(node.next‹?›), _ => 1 }
}
fn last(list: List‹list›&) -> i64 {
    match list { Node‹node› node => size(node.next‹next›), _ => 1 }
}
",
    )]);
}

/// Recovery treats `var` as a name and consumes one loop's body in the next loop's header.
#[test]
fn a_variable_in_broken_code_can_hide_those_before_it() {
    check(&[(
        "main.goose",
        "fn main() {
    var size‹=size› = 1;
    let other‹=other› = 2;
    print(size‹size›, other‹other›);
    ( var size = 3;
    print(size‹?›, other‹other›);
    let size‹=new› = 4;
    print(size‹new›);
    let more,, other = both();
    print(other‹?›, size‹new›);
}
fn sum(rows‹=rows›: i64[>..]&, all: i64[>..]&, n: i64) {
    let end‹=end› = n;
    let s = 5;
    for s in n * n { rows] += all[s‹?›]; }
    for s in n * end { rows[s‹?›] += end; }
    print(rows‹rows›, end‹end›);
}
",
    )]);
}

/// Without the brace after `cells`, the parser leaves out `.cells if cell`.
#[test]
fn what_the_parser_left_out_changes_the_types_around_it() {
    check(&[(
        "main.goose",
        "struct Row { width: i64, cells‹=cells›: Cell[>..] }
struct Cell { width: i64 }
fn main() {}
fn find(row‹=row›: Row&, width‹=width›: i64) -> i64 {
    for cell, i in row‹row›.cells  if cell.width‹?› == width‹width› { return i; } }
    return -1;
}
",
    )]);
}

#[test]
fn defaults_cannot_use_what_hides_a_global() {
    check(&[(
        "main.goose",
        "let step = 1;
let limit = 2;
fn grow(step: i64, by: i64 = step‹?›) -> i64 { step + by }
fn main() {
    let limit = 3;
    fn cut(n: i64 = limit‹?›) -> i64 { n }
    print(grow(1), cut(), limit);
}
",
    )]);
}

#[test]
fn a_mistake_in_a_function_does_not_reach_others() {
    check(&[
        (
            "main.goose",
            "import shapes;\nfn main() { area‹area›(1); edge‹edge›(2); }\n",
        ),
        (
            "shapes.goose",
            "fn edge‹=edge›(n‹=n›: i64) { area‹area›(n‹n›); }
fn area‹=area›(width‹=width›: i64) { let w = width‹width› + * 2; print(w); }
fn last(n‹=other›: i64) { edge‹edge›(n‹other›); }
",
        ),
    ]);
}

// --- Incremental indexing and limits ---

const PARTS: &[(&str, &[&[&str]])] = &[
    (
        "app/main.goose",
        &[
            &["import std;\n", "import lib from \"../lib\";\n"],
            &[
                "import shapes;\n",
                "import .shapes;\n",
                "import lib.shapes;\n",
            ],
            &["import shared;\n"],
            &["namespace app;\n"],
            &["fn main() {\n", "fn start() {\n", "fn main( {\n"],
            &[
                "    let c = Circle { r: 1 };\n",
                "    let c = lib::Circle { r: 1 };\n",
            ],
            &["    print(c.r, size(c), c.size(), max(c.r, 1));\n"],
            &[
                "    each(c) { print(it.r, size(it)); };\n",
                "    each(c) { x => x.r; };\n",
            ],
            &["}\n"],
        ],
    ),
    (
        "app/shapes.goose",
        &[
            &["namespace lib;\n", "namespace app;\n"],
            &[
                "struct Circle { r: i64 }\n",
                "struct Circle { r: Radius }\n",
                "type Circle = Radius;\n",
            ],
            &[
                "fn size(c: Circle&) -> i64 { c.r }\n",
                "fn size<T>(c: T) -> Circle { c }\n",
            ],
            &[
                "fn each<F>(c: Circle&) { F(c); }\n",
                "fn each<F>(c: Circle&) { F(); }\n",
            ],
        ],
    ),
    (
        "lib/shapes.goose",
        &[
            &["namespace lib;\n"],
            &[
                "enum Circle { Small { r: i64 }, Large }\n",
                "struct Circle { r: i64 }\n",
            ],
            &["fn size(c: Circle.Small) -> i64 { c.r }\nfn size(c: Circle.Large) -> i64 { 2 }\n"],
            &[
                "fn max(a: i64, b: i64) -> i64 { a }\n",
                "fn max(a b) -> {\n",
            ],
        ],
    ),
    (
        "shared.goose",
        &[
            &["struct Radius { r: i64 }\n"],
            &["fn size(r: Radius&) -> i64 { r.r }\n", "let size = 3;\n"],
            &["import app.shapes;\n"],
        ],
    ),
    (
        "test.goose",
        &[
            &["import shared;\n"],
            &["import app.shapes;\n"],
            &["fn main() { size(1); }\n"],
        ],
    ),
];

fn project() -> Texts {
    let parts = PARTS.iter().map(|(path, parts)| {
        let text = parts.iter().map(|part| part[0]).collect::<String>();
        ((*path).to_owned(), text)
    });
    parts.collect()
}

#[test]
fn an_edit_leads_to_the_same_as_a_fresh_run() {
    check::edits(&Goose, PARTS, 40);
}

#[test]
fn code_that_only_moves_changes_nothing_elsewhere() {
    check::moves(&Goose, &project());
}

#[test]
fn an_unreadable_file_could_contain_anything() {
    check::unreadable_files(&Goose, &project(), &[]);
}

#[test]
fn broken_code_and_states_are_survived() {
    check::broken_code(&Goose, &project(), 200);
    check::broken_states(&Goose, &project(), 200);
}

/// Overlapping import chains force quadratic program membership.
#[test]
fn a_project_that_is_too_large_has_no_links() {
    let files = (0..3_000).map(|number| {
        let next = number + 1;
        (
            format!("m{number}.goose"),
            format!("import .m{next};\nfn main() {{ f(1); }}\n"),
        )
    });
    let last = ("m3000.goose".to_owned(), "fn f(x: i64) {}\n".to_owned());
    let run = run(&Goose, &files.chain([last]).collect(), None);
    assert_eq!(run.summary.unfinished, 3_001);
}

/// Outer links depend on types from deeper levels.
#[test]
fn code_that_is_nested_too_deep_stays_open() {
    let declarations = "struct Node { next: Node& }
struct Other { next: Other& }
struct Box<T> { item: T }
fn wrap(n: Node&) -> Node& { n }
fn wrap(o: Other&) -> Other& { o }
fn main() { run(Node {}); }
";
    let nested = |code: &dyn Fn(usize) -> String| {
        check::nesting(&Goose, |depth| {
            let code = code(depth);
            texts(&[(
                "main.goose",
                &format!("{declarations}fn run(start: Node&) {{\n{code}\n}}\n"),
            )])
        });
    };
    let around = |before: &str, inside: &str, after: &str, depth: usize| {
        format!("{}{inside}{}", before.repeat(depth), after.repeat(depth))
    };
    nested(&|depth| around("(", "start", ".next)", depth) + ";");
    nested(&|depth| around("wrap(", "start", ").next", depth) + ";");
    nested(&|depth| around("[", "start", "][0].next", depth) + ";");
    nested(&|depth| around("start.wrap().next.next; -(", "start", ")", depth) + ";");
    nested(&|depth| around("{ ", "start", " }.next", depth) + ";");
    nested(&|depth| around("if true { ", "start", ".next } else { start }.next", depth) + ";");
    nested(&|depth| around("match 1 { _ => ", "start", " }.next", depth) + ";");
    nested(&|depth| around("for start in [start] {\n", "start.next;", "\n}", depth));
    nested(&|depth| around("wrap(start) { x => x;\n", "start.next;", "\n};", depth));
    nested(&|depth| format!("let x:\n{}; x.item;", around("Box<", "Node", ">", depth)));
    nested(&|depth| around("(", "start", " as Node&).next", depth) + ";");
    nested(&|depth| {
        around(
            "fn inner(start: Node&) -> Node& {\n",
            "start.next",
            "\n}\ninner(start).next",
            depth,
        ) + ";"
    });
}

/// Flat chains must fit the work budget despite the depth of the parse tree.
#[test]
fn long_chains_are_linked() {
    let conditions = "if start.next == start { 1 } else ".repeat(2_000);
    let sum = "start.next.age + ".repeat(5_000);
    let code = format!(
        "struct Node {{ next: Node&, age: i64 }}
fn main() {{}}
fn run(start: Node&) -> i64 {{ {conditions}{{ {sum}1 }} }}
"
    );
    let run: Run = run(&Goose, &texts(&[("main.goose", &code)]), None);
    assert_eq!(run.summary.unfinished, 0);
    let document = &run.documents["main.goose"];
    let is_open = |symbol: &String| symbol.starts_with("frigg open ");
    assert!(!document.symbols.iter().any(is_open));
    let references = document
        .occurrences
        .iter()
        .filter(|one| !one.is_definition)
        .count();
    assert_eq!(references, 1 + 1 + 2_000 * 3 + 5_000 * 3);
}
