//! Nim link targets across imports, overloads and template expansion, including
//! bindings that depend on which `when` branch is active.

use std::collections::BTreeMap;
use std::fmt::Write;

use frigg_scip::check::{self, Run, Texts, run};
use frigg_scip::{File, OUTSIDE_PREFIX, Summary, update};
use frigg_scip_nim::Nim;

fn texts(files: &[(&str, &str)]) -> Texts {
    let files = files.iter();
    files
        .map(|(path, text)| ((*path).to_owned(), (*text).to_owned()))
        .collect()
}

fn resolve(files: &[(&str, &str)]) -> Run {
    let run = run(&Nim, &texts(files), None);
    assert_eq!(run.summary.unfinished, 0);
    run
}

/// Omits external references and marks open ones with `?`. Locals use their
/// declaration's one-based line and zero-based UTF-8 byte column.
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
            match symbol.strip_prefix("frigg open nim . ") {
                Some(name) => format!("?{}", name.trim_end_matches('.')),
                None => symbol.trim_start_matches("frigg nim . . ").replace('`', ""),
            }
        };
        let _ = write!(out, " {symbol}");
    }
    out.trim().to_owned()
}

#[test]
fn imports_lead_to_their_modules() {
    let run = resolve(&[
        ("app.nimble", "version = \"1.0\"\nsrcDir = \"src\"\n"),
        (
            "src/app/shapes.nim",
            "import colors\nexport colors\ntype Shape* = object\nproc area*(s: Shape): int = 1\nproc hidden() = discard\n",
        ),
        (
            "src/app/colors.nim",
            "proc red*(): int = 1\nproc blue*(): int = 2\n",
        ),
        (
            "src/app/more.nim",
            "proc extra() = discard\nextra()\ninner()\n",
        ),
        (
            "src/app/both.nim",
            "import shapes, ../other\nfrom colors import blue\nproc inner() = discard\ninclude more\nextra()\nother.run()\nred()\nblue()\nhidden()\n",
        ),
        ("src/other.nim", "proc run*() = discard\n"),
        (
            "tests/t1.nim",
            "import app/[shapes as sh, colors]\nimport app/both except inner\nimport other {.all.}\nvar s: sh.Shape\necho area(s), s.area\ncolors.red()\nrun()\n",
        ),
    ]);
    assert_eq!(
        names(&run, "src/app/both.nim", ..),
        "\
1: src/app/shapes.nim/ src/other.nim/
2: src/app/colors.nim/ src/app/colors.nim/blue().
4: src/app/more.nim/
5: src/app/more.nim/extra().
6: src/other.nim/ src/other.nim/run().
7: src/app/colors.nim/red().
8: src/app/colors.nim/blue().
9: ?hidden"
    );
    // Included declarations belong to the enclosing module.
    assert_eq!(
        names(&run, "src/app/more.nim", ..),
        "2: src/app/more.nim/extra().\n3: src/app/both.nim/inner()."
    );
    assert_eq!(
        names(&run, "tests/t1.nim", ..),
        "\
1: src/app/shapes.nim/ src/app/shapes.nim/ src/app/colors.nim/
2: src/app/both.nim/ ?inner
3: src/other.nim/
4: src/app/shapes.nim/ src/app/shapes.nim/Shape#
5: src/app/shapes.nim/area(). tests/t1.nim/s. tests/t1.nim/s. src/app/shapes.nim/area().
6: src/app/colors.nim/ src/app/colors.nim/red().
7: src/other.nim/run()."
    );
}

#[test]
fn only_the_explicit_package_alias_is_local() {
    let code = "\
import zippy/tarballs as zippy_tarballs
import zippy/ziparchives as zippy_zips
type Box = object
  extractAll: int
proc extractAll() = discard
proc unpack() =
  zippy_zips.extractAll()
  zippy_tarballs.extractAll()
  block:
    let zippyZips = Box()
    discard zippy_zips.extractAll
  zippyZips.extractAll()
var archive: zippy_zips.Archive
export zippy_tarballs
";
    let collisions = "\
import zippy/ziparchives as unpack
import zippy/tarballs as un_pack
unpack.extractAll()
when defined(feature):
  import zippy/ziparchives as optional
optional.extractAll()
";
    let mut files = texts(&[("app.nim", code), ("other.nim", collisions)]);
    let before = run(&Nim, &files, None);
    assert_eq!(before.summary.unfinished, 0);
    assert_eq!(
        names(&before, "app.nim", ..).replace("app.nim/", ""),
        "\
7: 2:28
8: 1:25
10: Box#
11: 10:8 Box#extractAll.
12: 2:28
13: 2:28
14: 1:25"
    );
    assert_eq!(names(&before, "other.nim", ..), "");
    let doc = &before.documents["app.nim"];
    for (line, column) in [(1, 7), (1, 13), (2, 7), (2, 13), (7, 13), (8, 17)] {
        assert!(doc.occurrences.iter().any(|occ| {
            occ.place.start_line + 1 == line
                && occ.place.start_column == column
                && doc.symbols[occ.symbol as usize].starts_with(OUTSIDE_PREFIX)
        }));
    }

    // Adding the module redirects the alias from a local symbol to the file.
    files.insert(
        "zippy/ziparchives.nim".into(),
        "type Archive* = object\nproc extractAll*() = discard\n".into(),
    );
    let after = run(&Nim, &files, Some(&before));
    assert_eq!(after.summary.unfinished, 0);
    assert_eq!(
        names(&after, "app.nim", 2..=7).replace("zippy/ziparchives.nim/", "z/"),
        "2: z/ z/\n7: z/ z/extractAll()."
    );
}

#[test]
fn a_concept_can_use_a_private_type_predicate_without_exporting_it() {
    let rules = "\
type Sample = object
proc hasDefaultValue(t: typedesc): bool = true
type Ready* = concept type Sample
  hasDefaultValue(Sample)
discard hasDefaultValue(Sample)
type Self = object
type Factory = concept
  proc build(x: Self): Sample
";
    let client = "\
import rules
from std/typetraits import hasDefaultValue
type Checked = concept type Item of Ready
  hasDefaultValue(Item)
discard hasDefaultValue(int)
";
    let run = resolve(&[
        ("rules.nim", rules),
        ("client.nim", client),
        (
            "other.nim",
            "import rules\ntype Needs = concept type T\n  hasDefaultValue(T)\n",
        ),
    ]);
    assert_eq!(
        names(&run, "rules.nim", ..),
        "\
4: rules.nim/hasDefaultValue(). 3:27
5: rules.nim/hasDefaultValue(). rules.nim/Sample#
8: rules.nim/Sample#"
    );
    assert_eq!(
        names(&run, "client.nim", 3..),
        "3: rules.nim/Ready#\n4: 3:28"
    );
    assert_eq!(names(&run, "other.nim", 3..), "3: ?hasdefaultvalue 2:26");
}

#[test]
fn a_concept_requirement_is_not_a_call_on_a_known_value() {
    let code = "\
let entry = 1
proc accepts(x: int): bool = true
proc acceptsType(t: typedesc[int]): bool = true
proc checkKind(x: int): bool = true
proc checkKind(t: typedesc): bool = true
type Rule = concept entry, var dest, type Key
  accepts(entry)
  dest.accepts()
  acceptsType(Key)
  checkKind(Key)
  accepts(Key)
  later(Key)
proc later(t: typedesc): bool = true
discard accepts(entry)
";
    let run = resolve(&[("app.nim", code)]);
    assert_eq!(
        names(&run, "app.nim", 6..).replace("app.nim/", ""),
        "\
7: ?accepts 6:20
8: 6:31 ?accepts
9: ?acceptstype 6:42
10: checkKind(+1). 6:42
11: ?accepts 6:42
12: ?later 6:42
14: accepts(). entry."
    );
}

#[test]
fn an_unrelated_library_import_does_not_hide_a_reexported_operator() {
    let run = resolve(&[
        (
            "queries.nim",
            "macro `?`*(table: string | int, key: untyped): untyped = discard\n",
        ),
        (
            "routes.nim",
            "when enabled:\n  import queries\n  export queries\n",
        ),
        // `std/uri` defines a competing `?`, but it isn't visible from app.nim.
        ("other.nim", "import std/uri\n"),
        (
            "app.nim",
            r#"import routes, pkg/unknown
serve:
  return {"arr": queryArr?a,
          "val": query?b}
pathParams:
  param? int = 1
macro `->`(route, at, body: untyped): untyped = discard
"/get" -> get:
  echo query?hello
"#,
        ),
        (
            "both.nim",
            "import routes, std/uri, pkg/unknown\ndiscard table?key\n",
        ),
    ]);
    let queries = &run.documents["queries.nim"];
    let operator = queries
        .occurrences
        .iter()
        .find(|occ| occ.is_definition && occ.place.start_column == 7 && occ.place.end_column == 8);
    let symbol = &queries.symbols[operator.expect("the unquoted ?").symbol as usize];
    let app = &run.documents["app.nim"];
    let uses = app
        .occurrences
        .iter()
        .filter(|occ| !occ.is_definition && &app.symbols[occ.symbol as usize] == symbol);
    let spans = uses.map(|occ| {
        (
            occ.place.start_line,
            occ.place.start_column,
            occ.place.end_column,
        )
    });
    assert_eq!(
        spans.collect::<Vec<_>>(),
        [(2, 25, 26), (3, 22, 23), (8, 12, 13)]
    );
    assert_eq!(names(&run, "both.nim", 2..), "2: ?table ?`?` ?key");
}

#[test]
fn explicit_type_arguments_exclude_overloads_that_cannot_bind_them() {
    let code = "\
proc rank[T](x: T): int = 0
proc rank(x: int): int = 1
proc pick[T](x: int): int = 0
proc pick[T](x: string): int = 1
discard rank[int](1)
discard rank(1)
discard rank[int, int](1)
discard pick[int](unknown)
";
    let run = resolve(&[("app.nim", code)]);
    assert_eq!(
        names(&run, "app.nim", 5..).replace("app.nim/", ""),
        "5: rank().\n6: rank(+1).\n7: ?rank\n8: ?pick"
    );
}

#[test]
fn bracket_calls_use_the_field_and_all_operands_and_track_overload_edits() {
    let data = "\
type Data* = object
proc `[]`*(d: Data, i: int): char = 'a'
proc `[]`*[T, U: Ordinal](d: Data, s: HSlice[T, U]): Data = d
proc `[]=`*(d: Data, i: int, n: int) = discard
proc `[]=`*(d: Data, i: int, c: char) = discard
";
    let app = "\
import data
type View = object
  buf: Data
proc clip[A, B](v: View, s: HSlice[A, B]): Data =
  v.buf[s]
proc read(v: View, i: int): char =
  v.buf[i]
proc put(v: View, i: int, c: char) =
  v.buf[i] = c
";
    let mut files = texts(&[("data.nim", data), ("app.nim", app)]);
    let before = run(&Nim, &files, None);
    assert_eq!(before.summary.unfinished, 0);
    assert_eq!(
        names(&before, "app.nim", 5..).replace("app.nim/", ""),
        "\
5: clip().(v) View#buf. data.nim/[](+1). clip().(s)
6: View#
7: read().(v) View#buf. data.nim/[](). read().(i)
8: View#
9: put().(v) View#buf. data.nim/[]=(+1). put().(i) put().(c)"
    );
    // The setter is no longer applicable. Do not fall back to the getter.
    files.insert("data.nim".into(), data.replace("c: char", "c: string"));
    let after = run(&Nim, &files, Some(&before));
    assert_eq!(after.documents, run(&Nim, &files, None).documents);
    assert_eq!(
        names(&after, "app.nim", 9..).replace("app.nim/", ""),
        "9: put().(v) View#buf. ?`[]=` put().(i) put().(c)"
    );
}

#[test]
fn bracket_calls_do_not_guess_for_builtins_or_ambiguous_overloads() {
    let code = "\
type Box = object
proc `[]`(b: Box, i: int): int = i
proc `[]`(b: Box, i: string): int = 0
proc `[]=`(b: Box, i: int, c: char) = discard
proc `[]=`(b: Box, i: int, n: int) = discard
var a: array[2, int]
var s: string
var p: ptr UncheckedArray[int]
var b: Box
a[0] = p[0]
p[0] = a[0]
s[0] = s[1]
discard p[]
discard b[unknown]
b[0] = unknown
";
    let run = resolve(&[("app.nim", code)]);
    let doc = &run.documents["app.nim"];
    let brackets = doc.occurrences.iter().filter_map(|occ| {
        let at = occ.place;
        let line = code.lines().nth(at.start_line as usize)?;
        let text = line.get(at.start_column as usize..at.end_column as usize)?;
        (text == "[").then(|| (at.start_line + 1, doc.symbols[occ.symbol as usize].as_str()))
    });
    assert_eq!(
        brackets.collect::<Vec<_>>(),
        [
            (14, "frigg open nim . `[]`."),
            (15, "frigg open nim . `[]=`."),
        ]
    );
}

#[test]
fn quote_splices_keep_their_binding_but_not_the_type_of_the_syntax_tree() {
    let ops = "\
import std/macros
type Box*[T] = object
proc expand*[T](box: Box[T], key: string, prefix = false, exact = false) = discard
proc pick*(x: NimNode) = discard
proc pick*(x: string) = discard
";
    let app = r#"import std/macros, ops, pkg/unknown
macro build(): untyped =
  let slot = ident("box")
  proc calls(): NimNode =
    quote do:
      expand(`slot`, "a", true)
      `slot`.expand("b", true)
      `slot`.expand("c", 1)
      pick(`slot`)
      `slot`.pick()
      `slot`.expand(`slot`)
      let expand = proc(key: string) = discard
      expand("d")
  result = newStmtList()
  result.add(quote do:
    var `slot`: Box[string])
  result.add(calls())
  pick(`slot`)
  template quote(body: untyped) = body
  quote do: pick(`slot`)
"#;
    let mut files = texts(&[("ops.nim", ops), ("app.nim", app)]);
    let before = run(&Nim, &files, None);
    assert_eq!(
        names(&before, "app.nim", 6..),
        "\
6: ops.nim/expand(). 3:6
7: 3:6 ops.nim/expand().
8: 3:6 ?expand
9: ?pick 3:6
10: 3:6 ?pick
11: 3:6 ?expand 3:6
13: 12:10
14: ?result
15: ?result
16: ops.nim/Box#
17: ?result 4:7
18: ops.nim/pick(). 3:6
19: 19:17
20: ?quote ops.nim/pick(). 3:6"
    );
    // An unknown receiver could have a callable field or acquire an overload
    // at the expansion site. Neither changes the direct call's binding.
    for other in [
        "type Other = object\n  expand: proc(key: string, prefix: bool)\n",
        "proc expand(x: int, key: string, prefix: bool) = discard\n",
    ] {
        files.insert("model.nim".into(), other.into());
        let after = run(&Nim, &files, Some(&before));
        assert_eq!(after.documents, run(&Nim, &files, None).documents);
        assert_eq!(
            names(&after, "app.nim", 6..=7),
            "6: ops.nim/expand(). 3:6\n7: 3:6 ?expand"
        );
    }
}

#[test]
fn quote_splices_recover_declared_objects_through_immutable_aliases() {
    let code = r#"import std/macros
type Cfg = object
  sep: char
proc flags(c: NimNode): int = 0
proc flags(c: Cfg): int = 1
proc sep(c: Cfg): char = ','
macro build(cf: Cfg = Cfg()): untyped =
  discard cf.flags
  result = quote do: discard `cf`.flags
  let cf = cf
  let copy = copyNimTree(cf)
  var other = cf
  other = ident("x")
  result = quote do:
    proc parser() =
      discard `cf`.flags
      discard `cf`.sep
      discard `copy`.flags
      discard `other`.flags
  discard cf.flags
  let alias = cf
  alias[0] = ident("y")
  result = quote do: discard `cf`.flags
"#;
    let run = resolve(&[("app.nim", code)]);
    assert_eq!(
        names(&run, "app.nim", 8..).replace("app.nim/", ""),
        "\
8: build!(cf) flags().
9: ?result build!(cf) flags(+1).
10: build!(cf)
11: 10:6
12: 10:6
13: 12:6
14: ?result
16: 10:6 flags(+1).
17: 10:6 Cfg#sep.
18: 11:6 ?flags
19: 12:6 ?flags
20: 10:6 flags().
21: 10:6
22: 21:6
23: ?result 10:6 ?flags"
    );
}

#[test]
fn an_optional_macro_field_is_not_a_routine_value_from_the_includer() {
    let schema = "\
import pkg/schema
describe:
  Notice extends Packet:
    report ?: Details
";
    let app = "\
type Details = object
include fields
proc report(n: int) = discard
let callback = report
";
    let operator = "\
proc `?:`(a, b: int) = discard
let value = 1
example:
  value ?: 2
";
    let run = resolve(&[
        ("fields.nim", schema),
        ("app.nim", app),
        ("op.nim", operator),
    ]);
    assert_eq!(
        names(&run, "fields.nim", 4..),
        "4: ?report ?`?:` app.nim/Details#"
    );
    assert_eq!(names(&run, "app.nim", 4..), "4: app.nim/report().");
    assert_eq!(names(&run, "op.nim", 4..), "4: op.nim/value. op.nim/?:().");
}

#[test]
fn a_template_can_read_an_input_and_rebind_it_for_each_body() {
    let code = r#"template narrow(data, kind, body) =
  if data.len > 0:
    var data = kind(data)
    body
template unpack(message, name, body) {.dirty.} =
  if message[0] != ' ':
    let name = message[0..0]
    narrow(name, string):
      body
proc dispatch() =
  let message = "request"
  let payload = "outer"
  narrow(message, string):
    discard message
    message.unpack(payload):
      discard message
      discard payload
  narrow(message, string):
    message.unpack(textDoc):
      discard message
      discard textDoc
      block:
        let message = "first"
        discard message
      block:
        let message = "second"
        discard message
      discard message
  discard message
  discard payload
"#;
    let run = resolve(&[("app.nim", code)]);
    // The two `narrow` arguments are both inputs and distinct definitions.
    // `payload` and `textDoc` are definitions only, even with a same-named outer value.
    assert_eq!(
        names(&run, "app.nim", 13..).replace("app.nim/", ""),
        "\
13: narrow! 11:6
14: 13:9
15: 13:9 unpack!
16: 13:9
17: 15:19
18: narrow! 11:6
19: 18:9 unpack!
20: 18:9
21: 19:19
24: 23:12
27: 26:12
28: 18:9
29: 11:6
30: 12:6"
    );
}

#[test]
fn dirty_template_locals_follow_the_selected_block() {
    let code = r#"import pkg/schema
template checked(data, kind, code) =
  if data.len > 0:
    var data = kind(data)
    code
proc stash(fileuri: string): string = fileuri
template request(message, kind, name, body) {.dirty.} =
  if message.len > 0:
    let name = message
    checked(name, kind):
      let
        fileuri = name.uri
        filestash = stash(fileuri)
      when kind isnot OutlineParams:
        let
          rawLine = name.line
          rawChar = name.character
      body
template notification(message, kind, name, body) {.dirty.} =
  if message.len > 0:
    let name = message
    checked(name, kind):
      if name.valid:
        let fileuri = name.uri
        let filestash = stash(fileuri)
        body
proc dispatch(message: string) =
  block:
    message.request(PositionParams, payload):
      discard (fileuri, filestash, rawLine + 1, rawChar)
      block:
        let rawLine = 1
        discard rawLine
      discard raw_line
  block:
    message.request(PositionParams, again):
      discard (rawLine, rawChar)
  block:
    message.request(Outline_Params, outline):
      discard (fileuri, filestash, rawLine, rawChar)
  block:
    message.notification(ChangeParams, change):
      discard (fileuri, filestash)
  discard (fileuri, filestash, rawLine, rawChar)
  block:
    let rawLine = 0
    message.request(PositionParams, another):
      discard (rawLine, rawChar)
"#;
    let run = resolve(&[("app.nim", code)]);
    let lines = |line| names(&run, "app.nim", line..=line);
    assert_eq!(lines(6), "6: app.nim/stash().(fileuri)");
    assert_eq!(lines(30), "30: 12:8 13:8 16:10 17:10");
    assert_eq!(lines(33), "33: 32:12");
    assert_eq!(lines(34), "34: 16:10");
    assert_eq!(lines(37), "37: 16:10 17:10");
    assert_eq!(lines(40), "40: 12:8 13:8 ?rawline ?rawchar");
    assert_eq!(lines(43), "43: 24:12 25:12");
    assert_eq!(lines(44), "44: ?fileuri ?filestash ?rawline ?rawchar");
    // The imported types could alias one another. Only rawChar has no alternative.
    assert_eq!(lines(48), "48: ?rawline 17:10");
}

#[test]
fn a_dirty_template_can_capture_values_shared_by_every_main_call() {
    let code = r#"proc bounds(s: string, size: int; a, b: var int) = discard
proc bounds(s: string, size: int) = discard
when isMainModule:
  var a, b: int
  template checkIt(s: string) {.dirty.} =
    bounds(s, 10, a, b)
    echo s, a, b
  checkIt("x"); check_it("y")
"#;
    let links = |code: &str| {
        let run = resolve(&[("app.nim", code)]);
        names(&run, "app.nim", 6..=6).replace("app.nim/", "")
    };
    assert_eq!(links(code), "6: bounds(). checkIt!(s) a. b.");
    // One expansion in another scope invalidates an otherwise unique arity match.
    for uncertain in [
        format!("{code}  block:\n    var a, b: int\n    checkIt(\"z\")\n"),
        format!(
            "{code}  block:\n    proc bounds(s: string, n: int; x, y: var int) = discard\n    checkIt(\"z\")\n"
        ),
        code.replace("isMainModule", "defined(feature)"),
        code.replace("checkIt(s:", "checkIt*(s:"),
        code.replace("check_it(\"y\")", "checkIt($a)"),
        code.replace("echo s, a, b", "let local = s"),
    ] {
        assert_eq!(
            links(&uncertain),
            "6: ?bounds checkIt!(s) ?a ?b",
            "{uncertain}"
        );
    }
}

#[test]
fn a_local_dirty_template_requires_the_same_parameter_at_every_call() {
    let code = r#"import std/streams
proc readChunk(stream: Stream, missedEscape: var bool): string =
  template takeChunk: untyped {.dirty.} =
    missedEscape = false
    let chunk = stream.readStr(1)
    if chunk.len > 0:
      result.add(stream.readStr(2))
  if missedEscape:
    takeChunk()
  while true:
    let c = stream.readStr(1)
    case c[0]
    of 'x':
      take_chunk()
    else:
      return
proc exec() =
  var missedEscape = false
  discard missedEscape
"#;
    let run = resolve(&[("app.nim", code)]);
    let lines = |line| names(&run, "app.nim", line..=line);
    assert_eq!(lines(4), "4: app.nim/readChunk().(missedEscape)");
    assert_eq!(lines(5), "5: app.nim/readChunk().(stream)");
    assert_eq!(lines(7), "7: ?result app.nim/readChunk().(stream)");
    assert_eq!(lines(19), "19: 18:6");

    // Only one parameter is shadowed at the second expansion.
    let shadow = code.replace(
        "take_chunk()",
        "var missed_escape = true\n      take_chunk()",
    );
    let run = resolve(&[("app.nim", &shadow)]);
    assert_eq!(
        names(&run, "app.nim", 4..=5),
        "4: ?missedescape\n5: app.nim/readChunk().(stream)"
    );

    // A use passed as syntax is not a proven expansion in the proc's scope.
    let forwarded = code.replace("take_chunk()", "discard compiles(take_chunk())");
    let run = resolve(&[("app.nim", &forwarded)]);
    assert_eq!(
        names(&run, "app.nim", 4..=5),
        "4: ?missedescape\n5: ?stream"
    );
}

#[test]
fn implicit_results_stay_open_but_keep_their_own_tuple_fields() {
    let code = r#"proc capture(): tuple[output: string, code: int] =
  result = ("", 0)
  block:
    let re_sult = result.output
    proc nested(): tuple[output: int] =
      result.output = 1
    discard result
  result.code = 0
proc show(result: int) =
  discard result
template keep(result: untyped): untyped = result
"#;
    let run = resolve(&[("app.nim", code)]);
    assert_eq!(
        names(&run, "app.nim", ..).replace("app.nim/", ""),
        "\
2: ?result
4: ?result capture().output.
6: ?result 5:25
7: 4:8
8: ?result capture().code.
10: show().(result)
11: keep!(result)"
    );
}

#[test]
fn a_dirty_template_does_not_lend_uncertain_bindings() {
    let code = "\
type Skip = object
type Alias = Skip
type Take = object
template guarded(kind, body) {.dirty.} =
  block:
    when kind isnot Skip:
      let position = 1
    when defined(feature):
      let optional = 1
    if true:
      let sibling = 1
    let privateName {.gensym.} = 1
    body
    let later = 1
template twice(body) {.dirty.} =
  body
  block:
    let repeated = 1
    body
proc useIt(kind: typedesc) =
  guarded(Take):
    discard (position, optional, sibling, privateName, later)
  guarded(Alias):
    discard position
  guarded(kind):
    discard position
  twice:
    discard repeated
";
    let run = resolve(&[("app.nim", code)]);
    assert_eq!(
        names(&run, "app.nim", 22..=22),
        "22: 7:10 ?optional ?sibling ?privatename ?later"
    );
    assert_eq!(names(&run, "app.nim", 24..=24), "24: ?position");
    assert_eq!(names(&run, "app.nim", 26..=26), "26: ?position");
    assert_eq!(names(&run, "app.nim", 28..=28), "28: ?repeated");
}

#[test]
fn a_conditional_template_input_stays_open() {
    let code = "\
when defined(readFirst):
  template prepare(n, body) =
    block:
      let n = n + 1
      body
else:
  template prepare(n, body) =
    block:
      let n = 1
      body
proc useIt() =
  let value = 1
  prepare(value):
    discard value
";
    let run = resolve(&[("app.nim", code)]);
    assert!(names(&run, "app.nim", 13..=13).ends_with(" ?value"));
}

#[test]
fn a_condition_local_shadows_the_parameter_only_after_its_initializer() {
    let code = "\
proc ready(score: int) =
  if (
    var score: auto = (score + 2)
    score >= 3):
    discard
  echo score
  if (
    let score = abs(
      score +
      score)
    score > 0):
    discard
  if (
    let score = abs score; score > 0):
    discard
";
    let run = resolve(&[("app.nim", code)]);
    assert_eq!(
        names(&run, "app.nim", ..).replace("app.nim/", ""),
        "\
3: ready().(score)
4: 3:8
6: ready().(score)
9: ready().(score)
10: ready().(score)
11: 8:8
14: ready().(score) 14:8"
    );
}

#[test]
fn when_is_narrows_only_the_tested_union_parameter_in_each_arm() {
    let code = "\
import pkg/analytics
type Event = object
  category, action, label, value: int
type Timing = object
  category, name, time, label: int
proc report(obj: Event | Timing | ref Exception, other: Event | Timing)
proc report(obj: Event | Timing | ref Exception, other: Event | Timing) =
  try:
    when obj is Event:
      discard ($obj.category, obj.action, obj.label, obj.value)
      discard other.label
      block:
        let o_bj = Timing()
        discard obj.category
      when other is Timing:
        discard (obj.label, other.label)
      discard other.label
    elif obj is Timing:
      discard ($obj.category, obj.name, obj.time, obj.label)
    else:
      discard obj.category
  except:
    discard obj.label
  discard obj.category
";
    let run = resolve(&[("app.nim", code)]);
    assert_eq!(
        names(&run, "app.nim", 9..).replace("app.nim/", ""),
        "\
9: report().(obj) Event#
10: report().(obj) Event#category. report().(obj) Event#action. report().(obj) Event#label. report().(obj) Event#value.
11: report().(other) ?label
13: Timing#
14: 13:12 Timing#category.
15: report().(other) Timing#
16: report().(obj) Event#label. report().(other) Timing#label.
17: report().(other) ?label
18: report().(obj) Timing#
19: report().(obj) Timing#category. report().(obj) Timing#name. report().(obj) Timing#time. report().(obj) Timing#label.
21: report().(obj) ?category
23: report().(obj) ?label
24: report().(obj) ?category"
    );
}

#[test]
fn a_union_needs_a_direct_positive_test_of_a_declared_arm() {
    let code = "\
type Event = object
  label: int
type Timing = object
  label: string
type Other = object
  label: bool
proc probe(obj: Event | Timing) =
  when obj isnot Event:
    discard obj.label
  when not (obj is Event):
    discard obj.label
  when obj is Event or obj is Timing:
    discard obj.label
  when obj is Other:
    discard obj.label
  if obj is Event:
    discard obj.label
  block:
    type Event = object
      label: string
    when obj is Event:
      discard obj.label
  block:
    template `is`(x, y: untyped): bool = true
    when obj is Event:
      discard obj.label
  opaque:
    when obj is Timing:
      discard obj.label
";
    let run = resolve(&[("app.nim", code)]);
    for line in [9, 11, 13, 15, 17, 22, 26, 29] {
        assert_eq!(
            names(&run, "app.nim", line..=line),
            format!("{line}: app.nim/probe().(obj) ?label")
        );
    }
}

#[test]
fn union_calls_are_not_hidden_by_an_unrelated_field() {
    let code = r#"import std/[asyncdispatch, asyncfile, streams], pkg/unknown
type Envelope = object
  report: string
proc report(s: Stream | AsyncFile, msg: string) {.multisync.} = discard
proc deliver(s: Stream | AsyncFile) {.multisync.} =
  await s.report("first")
  await s.report("second")
"#;
    let run = resolve(&[("app.nim", code)]);
    assert_eq!(
        names(&run, "app.nim", 6..).replace("app.nim/", ""),
        "6: deliver().(s) report().\n7: deliver().(s) report()."
    );
}

#[test]
fn bare_union_calls_can_resolve_despite_an_open_import() {
    let protocol = "\
import std/[asyncdispatch, asyncfile, streams]
proc readFrame*(s: Stream | AsyncFile): Future[string] {.multisync.} = discard
";
    let app = "\
import std/[asyncdispatch, asyncfile, streams], baseprotocol, pkg/unknown
type Packet = object
  pendingBytes: int
proc pendingBytes(s: Stream | AsyncFile | Packet): int = 0
macro generate(code: untyped): untyped = discard
proc main(ins: Stream | AsyncFile) {.multisync.} =
  let frame = await ins.readFrame
  discard ins.pendingBytes
  generate:
    discard ins.readFrame
proc probe(s: Stream | Packet, t: Stream | Missing, u: Missing) =
  discard s.pendingBytes
  discard s.readFrame
  discard t.readFrame
  discard u.readFrame
";
    let run = resolve(&[("baseprotocol.nim", protocol), ("app.nim", app)]);
    assert_eq!(
        names(&run, "app.nim", 7..=10).replace("app.nim/", ""),
        "\
7: main().(ins) baseprotocol.nim/readFrame().
8: main().(ins) pendingBytes().
9: generate!
10: main().(ins) ?readframe"
    );
    assert_eq!(
        names(&run, "app.nim", 12..).replace("app.nim/", ""),
        "\
12: probe().(s) ?pendingbytes
13: probe().(s) ?readframe
14: probe().(t) ?readframe
15: probe().(u) ?readframe"
    );
}

#[test]
fn a_union_call_needs_a_common_target_and_no_competing_field() {
    let code = "\
type A = object
type B = object
type C = object
  report: proc(n: int)
  send, save, show: int
proc report(s: A | B | C, n: int) = discard
proc send(s: A, n: int) = discard
proc save(s: A | B, text: string) = discard
proc show(s: A | B, n: int) = discard
proc show(s: A | B, n: Missing) = discard
proc run(s: A | C, t: A | Missing, u: A | B) =
  s.report(1)
  t.report(1)
  u.send(1)
  u.save(1)
  u.show(1)
";
    let run = resolve(&[("app.nim", code)]);
    assert_eq!(
        names(&run, "app.nim", 12..).replace("app.nim/", ""),
        "\
12: run().(s) ?report
13: run().(t) ?report
14: run().(u) ?send
15: run().(u) ?save
16: run().(u) ?show"
    );
}

#[test]
fn a_repeated_defined_guard_makes_an_earlier_routine_visible() {
    // std/xmltree also supplies newElement(sink string).
    let code = r#"import std/xmltree
when defined(js):
  discard newElement("before")
when defined(js):
  proc newElement(name: string): string = name
proc tag(name: string) =
  when defined(js):
    discard newElement(name)
  else:
    discard newElement("else")
  when defined(windows):
    discard newElement("other")
  discard newElement("outside")
  block:
    proc newElement(name: string) = discard
    when defined(js):
      newElement("shadowed")
when defined(js):
  discard newElement("after")
when defined(js) or defined(windows):
  discard newElement("compound")
block:
  template defined(symbol: untyped): bool = true
  when defined(js):
    discard newElement("custom test")
{.define: js.}
when defined(js):
  discard newElement("changed")
"#;
    let run = resolve(&[("tag.nim", code)]);
    // The earlier call can see only the external routine.
    assert_eq!(names(&run, "tag.nim", 3..=3), "");
    assert_eq!(
        names(&run, "tag.nim", 8..),
        "\
8: tag.nim/newElement(). tag.nim/tag().(name)
10: ?newelement
12: ?newelement
13: ?newelement
17: 15:9
19: tag.nim/newElement().
21: ?newelement
24: 23:11
25: ?newelement
28: ?newelement"
    );
}

#[test]
fn duplicate_types_in_one_section_do_not_resolve_by_order() {
    let code = "\
type
  TNode* = object
  PNode* = ptr TNode
  TNode* = object
  PNode* = ptr T_Node
proc local() =
  type
    Link = ptr TNode
    TNode = object
";
    let run = resolve(&[("nodes.nim", code)]);
    assert_eq!(names(&run, "nodes.nim", ..), "3: ?Tnode\n5: ?Tnode\n8: 9:4");
}

#[test]
fn incompatible_types_follow_their_when_arm_and_repeated_guard() {
    let code = "\
import std/xmltree
when defined(js):
  import std/dom
  type TagRef* = ref object of Element
    lazyFunc*: proc(): TagRef
else:
  type TagRef* = ref object
    parent*: TagRef
when defined(js):
  proc newElement(name: string): TagRef =
    result = TagRef()
  type VmTagRef = object
proc initTag(name: string): TagRef =
  when defined(js):
    result = newElement(name)
  else:
    result = TagRef(parent: nil)
    discard declared(VmTagRef)
when defined(windows):
  discard TagRef()
discard TagRef()
{.undef: js.}
when defined(js):
  discard TagRef()
";
    let run = resolve(&[
        ("tag.nim", code),
        ("app.nim", "import tag\nvar t: TagRef\n"),
    ]);
    assert_eq!(
        names(&run, "tag.nim", 5..).replace("tag.nim/", ""),
        "\
5: TagRef#
8: TagRef[1]#
10: TagRef#
11: ?result TagRef#
13: ?Tagref
15: ?result newElement(). initTag().(name)
17: ?result TagRef[1]# TagRef[1]#parent.
18: ?Vmtagref
20: ?Tagref
21: ?Tagref
24: ?Tagref"
    );
    assert_eq!(names(&run, "app.nim", 2..), "2: ?Tagref");
}

#[test]
fn alternative_values_follow_their_arm_or_the_same_module_constant() {
    let code = "\
const haveStatx* = defined(linux)
when haveStatx:
  var statxMask* = 7
  proc native(mask = statxMask) = discard
  var nativeOnly = 1
else:
  var statxMask* = cint(0)
  discard statxMask
  discard declared(nativeOnly)
proc query(mask = statxMask) =
  when haveStatx:
    discard statxMask
  else:
    discard statxMask
    discard declared(nativeOnly)
  block:
    const haveStatx = false
    when haveStatx:
      discard statxMask
when defined(haveStatx):
  discard statxMask
";
    let app = "import masks\ndiscard statxMask\ndiscard masks.statxMask\n";
    let run = resolve(&[("masks.nim", code), ("app.nim", app)]);
    assert_eq!(
        names(&run, "masks.nim", 4..=19).replace("masks.nim/", ""),
        "\
4: statxMask.
8: statxMask[1].
9: ?nativeonly
10: ?statxmask
11: haveStatx.
12: statxMask.
14: statxMask[1].
15: ?nativeonly
18: 17:10
19: ?statxmask"
    );
    assert_eq!(names(&run, "masks.nim", 21..), "21: ?statxmask");
    assert_eq!(
        names(&run, "app.nim", 2..),
        "2: ?statxmask\n3: masks.nim/ ?statxmask"
    );
}

#[test]
fn repeating_an_opaque_test_does_not_choose_a_value() {
    let code = "\
proc enabled(): bool = true
when enabled():
  var mask = 1
else:
  var mask = 0
when enabled():
  discard mask
else:
  discard mask
";
    let run = resolve(&[("masks.nim", code)]);
    assert_eq!(names(&run, "masks.nim", 7..), "7: ?mask\n9: ?mask");
}

#[test]
fn fields_and_parameters_use_the_type_in_their_own_branch() {
    let code = "\
when defined(js):
  type Node = ref object
    child: Node
  proc first(n: Node): Node = n.child.child
else:
  type Node = ref object
    parent: Node
  proc last(n: Node): Node = n.parent.parent
import settings
when defined(js):
  discard Node()
";
    let run = resolve(&[("tree.nim", code), ("settings.nim", "{.undef: js.}\n")]);
    assert_eq!(
        names(&run, "tree.nim", 4..).replace("tree.nim/", ""),
        "\
4: Node# Node# first().(n) Node#child. Node#child.
7: Node[1]#
8: Node[1]# Node[1]# last().(n) Node[1]#parent. Node[1]#parent.
9: settings.nim/
11: ?Node"
    );
}

#[test]
fn equivalent_when_types_and_forward_routines_still_share_symbols() {
    let code = "\
when defined(js):
  type Box*[T] = object
    value*: T
else:
  type Box*[T] = object
    value*: T
proc readBox*(box: Box[int]): int
proc readBox*(box: Box[int]): int = box.value
";
    let app = "import boxes\nvar b: Box[int]\ndiscard readBox(b)\n";
    let run = resolve(&[("boxes.nim", code), ("app.nim", app)]);
    assert_eq!(
        names(&run, "app.nim", 2..),
        "2: boxes.nim/Box#\n3: boxes.nim/readBox(). app.nim/b."
    );
}

#[test]
fn only_standard_strformat_interpolates_names_in_the_callers_scope() {
    let helpers = "import std/strformat\nexport strformat\nconst SPA_MAIN_FILE* = \"main\"\n";
    let app = r#"import ./helpers, std/options
echo fmt"{SPA_MAIN_FILE}.js"
echo fmt"{{SPA_MAIN_FILE}}"
echo """renderVdom({SPA_MAIN_FILE})"""
proc build(spa: string) =
  let SPA_MAIN_FILE = spa
  echo fmt"""📦 { SPA_MAIN_FILE } {spa:>10}"""
  let seenTimes = 2
  if seenTimes > 1:
    discard some(&"[{seenTimes} overloads]")
  echo &"{{seenTimes}}"
  echo "prefix" & "{seenTimes}"
"#;
    let custom = r#"import std/strformat
template fmt(s: string): string = s
template `&`(s: string): string = s
let file = 1
echo fmt"{file}"
echo &"{file}"
"#;
    let run = resolve(&[
        ("helpers.nim", helpers),
        ("app.nim", app),
        ("custom.nim", custom),
    ]);
    assert_eq!(
        names(&run, "app.nim", 2..=4),
        "2: helpers.nim/SPA_MAIN_FILE."
    );
    assert_eq!(
        names(&run, "app.nim", 7..),
        "7: 6:6 app.nim/build().(spa)\n9: 8:6\n10: 8:6"
    );
    let doc = &run.documents["app.nim"];
    let fields = doc.occurrences.iter().filter(|occ| {
        matches!(occ.place.start_line, 6 | 9)
            && !doc.symbols[occ.symbol as usize].starts_with(OUTSIDE_PREFIX)
    });
    let lines = app.lines().collect::<Vec<_>>();
    let fields = fields.map(|occ| {
        let line = lines[occ.place.start_line as usize];
        &line[occ.place.start_column as usize..occ.place.end_column as usize]
    });
    assert_eq!(
        fields.collect::<Vec<_>>(),
        ["SPA_MAIN_FILE", "spa", "seenTimes"]
    );
    assert_eq!(
        names(&run, "custom.nim", 5..),
        "5: custom.nim/fmt!\n6: custom.nim/&!"
    );
}

#[test]
fn format_expressions_link_the_receiver_in_the_current_scope() {
    let code = r#"import std/strformat
proc render(suggest: Suggest) =
  let len = 1
  echo &"""📦 {suggest.path.join(".")} {suggest.kind
  }, {suggest.line}"""
  echo fmt"{suggest.path[^1]}__{suggest.kind.name}"
  block:
    let suggest = "local"
    echo &" and { suggest.len-10:04} more"
  echo fmt"""{suggest.path.join("}:{len}")} {'}'} {suggest.len}"""
  echo &"""{"\"}{len}"} {suggest.line}"""
  echo &"{{suggest.len}}"
  echo "{suggest.len}" & "{suggest.len}"
  echo fmt"{other.suggest} {1:len} {suggest + len} {suggest..len}"
  echo fmt"{suggest.len:{len}}"
  echo fmt"""{suggest.path.join("}{len}}"""
"#;
    let run = resolve(&[("app.nim", code)]);
    assert_eq!(
        names(&run, "app.nim", 4..).replace("app.nim/render().", ""),
        "\
4: (suggest) (suggest)
5: (suggest)
6: (suggest) (suggest)
9: 8:8
10: (suggest) (suggest)
11: (suggest)"
    );
    let lines = code.lines().collect::<Vec<_>>();
    let doc = &run.documents["app.nim"];
    for occ in &doc.occurrences {
        if occ.place.start_line < 3
            || occ.is_definition
            || doc.symbols[occ.symbol as usize].starts_with(OUTSIDE_PREFIX)
        {
            continue;
        }
        let line = lines[occ.place.start_line as usize];
        let span = occ.place.start_column as usize..occ.place.end_column as usize;
        assert_eq!(&line[span], "suggest");
    }
}

#[test]
fn a_local_routine_must_take_enough_arguments_to_compete_in_a_template() {
    let code = "\
template answer(req: int, msg: string, code = 0) = discard
template answer(req: int, msg: string, code = 0, headers: string) = discard
template wrapper(req: int, data: string) = answer(req, data, 0, \"\")
";
    for (params, expected) in [
        ("id: int, data: string", "a.nim/answer[1]!"),
        ("id: int, data: string, code: int, h: string", "?answer"),
        ("args: varargs[untyped]", "?answer"),
    ] {
        let other = format!("register:\n  template answer({params}) = discard\n");
        let run = resolve(&[("a.nim", code), ("other.nim", &other)]);
        let line = names(&run, "a.nim", 3..);
        assert_eq!(line.split_whitespace().nth(1), Some(expected), "{params}");
    }
}

const SHAPES: &str = "\
type
  Color* = enum red, green
  Mood {.pure.} = enum calm, red
  Shape* = ref object of RootObj
    color*: Color
    size: int
  Circle = ref object of Shape
    radius*: float
  Box[T] = object
    inner: T
proc draw(s: Shape) = discard
proc draw(b: Box[int]) = discard
proc draw(n: int, times = 1) = discard
proc draw(n: string) = discard
proc make[T](inner: T): Box[T] = Box[T](inner: inner)
proc grow(s: var int) = discard
proc grow(s: string) = discard
method name(s: Shape): string {.base.} = \"\"
method name(c: Circle): string = \"\"
";

#[test]
fn calls_choose_by_the_types_of_the_arguments() {
    let code = "\
let circle = Circle(color: red, radius: 1.0)
draw(circle)
circle.draw
draw make(3)
draw make(circle).inner
draw 3, times = 2
draw \"a\"
var number = 4
grow(number)
number.grow()
grow($number)
circle.color = green
if circle.color == red: discard
echo Mood.red, circle.size, circle.name
for i, shape in [circle, circle]: shape.draw()
let f = proc(it: Circle): float = it.radius
echo f(circle)
draw(unknown)
";
    let run = resolve(&[("a.nim", &format!("{SHAPES}{code}"))]);
    assert_eq!(
        names(&run, "a.nim", 20..).replace("a.nim/", ""),
        "\
20: Circle# Shape#color. Color#red. Circle#radius.
21: draw(). circle.
22: circle. draw().
23: draw(+1). make().
24: draw(). make(). circle. Box#inner.
25: draw(+2). draw(+2).(times)
26: draw(+3).
28: grow(). number.
29: number. grow().
30: grow(+1). number.
31: circle. Shape#color. Color#green.
32: circle. Shape#color. Color#red.
33: Mood# Mood#red. circle. Shape#size. circle. name(+1).
34: circle. circle. 34:7 draw().
35: Circle# 35:13 Circle#radius.
36: f. circle.
37: ?draw"
    );
    let document = &run.documents["a.nim"];
    let symbol = |number: u32| document.symbols[number as usize].as_str();
    let mut declared = document.declarations.iter();
    let method = declared.find(|declared| symbol(declared.symbol).ends_with("name(+1)."));
    let base = method
        .and_then(|method| method.implements.first())
        .map(|base| symbol(*base));
    assert_eq!(base, Some("frigg nim . . `a.nim`/name()."));
}

#[test]
fn an_external_parameter_needs_the_same_unambiguous_import_to_choose_an_overload() {
    let switcher = "\
import tools/[cli, version, options]
type Params* = object
  command*: string
proc switchTo*(version: Version, p: Params) = discard
proc switchTo*(path: string, p: Params) = discard
proc inspect*(v: Version) = discard
proc inspect*(v: Other) = discard
";
    let app = "\
import tools/[cli, version], switcher
import tools/common as toolCommon
proc choose(v: Version, p: Params) =
  switchTo(v, p)
  switchTo(p.command, p)
  let other = p.command.newVersion
  switchTo(other, p)
  inspect(v)
";
    // Only channel isolates tools/version as the supplier of Version.
    let channel = "import tools/version\nproc check(v: Version) = discard\n";
    let mut files = texts(&[
        ("app.nim", app),
        ("switcher.nim", switcher),
        ("channel.nim", channel),
        (
            "other.nim",
            "import other/version, switcher\nproc choose(v: Version, p: Params) = switchTo(v, p)\n",
        ),
    ]);
    let before = run(&Nim, &files, None);
    assert_eq!(before.summary.unfinished, 0);
    assert_eq!(
        names(&before, "app.nim", 4..).replace("app.nim/", ""),
        "\
4: switcher.nim/switchTo(). choose().(v) choose().(p)
5: switcher.nim/switchTo(+1). choose().(p) switcher.nim/Params#command. choose().(p)
6: choose().(p) switcher.nim/Params#command.
7: ?switchto 6:6 choose().(p)
8: ?inspect choose().(v)"
    );
    assert!(names(&before, "other.nim", 2..).contains("?switchto"));
    // A second possible origin invalidates the link, even without editing either signature.
    files.insert(
        "more.nim".into(),
        channel.replace("tools/version", "tools/cli"),
    );
    let after = run(&Nim, &files, Some(&before));
    assert_eq!(after.documents, run(&Nim, &files, None).documents);
    assert!(names(&after, "app.nim", 4..=4).contains("?switchto"));
}

#[test]
fn imported_globals_keep_the_type_of_long_object_constructors() {
    let settings = format!(
        r#"type
  Config* = object
    hTabCols*: string
    reqSep*: bool
  Other* = object
    hTabCols*: string
    reqSep*: bool
var cfg* = Config(
  hTabCols: "{}", # longer than the retained expression limit
  reqSep: false)
"#,
        "x".repeat(1_024)
    );
    let app = "import settings\ncfg.hTabCols = \"short\"\ncfg.reqSep = true\n";
    let mut files = texts(&[("settings.nim", &settings), ("app.nim", app)]);
    let before = run(&Nim, &files, None);
    assert_eq!(before.summary.unfinished, 0);
    assert_eq!(
        names(&before, "app.nim", 2..).replace("settings.nim/", ""),
        "2: cfg. Config#hTabCols.\n3: cfg. Config#reqSep."
    );

    files.insert("settings.nim".into(), settings.replace("Config(", "Other("));
    let after = run(&Nim, &files, Some(&before));
    assert_eq!(after.documents, run(&Nim, &files, None).documents);
    assert_eq!(
        names(&after, "app.nim", 2..).replace("settings.nim/", ""),
        "2: cfg. Other#hTabCols.\n3: cfg. Other#reqSep."
    );
}

#[test]
fn long_calls_do_not_guess_a_factory_overload_or_an_ambiguous_object() {
    let model = "type Config* = object\n  label*: string\n";
    let settings = format!(
        r#"import first, second
proc Build(): first.Config = first.Config()
proc Build(value: string): int = value.len
let made* = Build(value = "{text}")
let ambiguous* = Config(label: "{text}")
"#,
        text = "x".repeat(1_024)
    );
    let app = "import settings\ndiscard made.label\ndiscard ambiguous.label\n";
    let run = resolve(&[
        ("first.nim", model),
        ("second.nim", model),
        ("settings.nim", &settings),
        ("app.nim", app),
    ]);
    assert_eq!(
        names(&run, "app.nim", 2..),
        "2: settings.nim/made. ?label\n3: settings.nim/ambiguous. ?label"
    );
}

#[test]
fn an_auto_result_can_supply_an_iterator_to_a_generic_overload() {
    let streams = r#"proc words*(path: string): auto =
  result = iterator(): string =
    yield path
proc both*[T](s: seq[T], it: iterator(): T) = discard
proc both*[T](it: iterator(): T, s: seq[T]) = discard
proc both*[T](s: seq[T], f: proc(): T) = discard
proc unsure*(): auto =
  result = iterator(): Missing = discard
"#;
    let app = r#"import streams
var paths: seq[string]
var counts: seq[int]
both(paths, words("in"))
both(words("in"), paths)
both(counts, words("in"))
both(words("in"), counts)
both(paths, unsure())
both(a, b)
both(s = paths, it = words("in"))
"#;
    let run = resolve(&[("streams.nim", streams), ("app.nim", app)]);
    assert_eq!(names(&run, "streams.nim", 2..=2), "2: ?result");
    assert_eq!(
        names(&run, "app.nim", 4..),
        "\
4: streams.nim/both(). app.nim/paths. streams.nim/words().
5: streams.nim/both(+1). streams.nim/words(). app.nim/paths.
6: ?both app.nim/counts. streams.nim/words().
7: ?both streams.nim/words(). app.nim/counts.
8: ?both app.nim/paths. streams.nim/unsure().
9: ?both
10: ?both ?s app.nim/paths. ?it streams.nim/words()."
    );
}

#[test]
fn only_scripts_get_the_implicit_exec_overload() {
    let code = r#"proc exec(args: varargs[string], exe = "tool", liveOutput = false) = discard
exec("stable")
exec("stable", liveOutput = true)
exec(@["stable"])
"#;
    let run = resolve(&[
        ("app.nim", code),
        ("build.nims", code),
        ("other.nim", "proc exec*(command: string) = discard\n"),
        ("client.nim", &format!("import other\n{code}")),
    ]);
    assert_eq!(
        names(&run, "app.nim", 2..),
        "2: app.nim/exec().\n3: app.nim/exec(). app.nim/exec().(liveOutput)\n4: app.nim/exec()."
    );
    // A real `exec(string)` beats a scalar packed into `varargs[string]`.
    assert_eq!(names(&run, "client.nim", 3..=3), "3: other.nim/exec().");
    assert_eq!(
        names(&run, "build.nims", 2..),
        "3: build.nims/exec(). build.nims/exec().(liveOutput)\n4: build.nims/exec()."
    );
}

/// Nim 2.4.4 selects the first overload in each pair.
#[test]
fn a_call_means_the_routine_that_fits_better() {
    let cases = [
        ("[T](x: T)", "(x: int8)", "1"),
        ("(x: int8)", "(x: Natural)", "1"),
        ("(x: Natural)", "(x: int8)", "300"),
        ("(x: int32)", "(x: float)", "size"),
        ("(x: int)", "(x: int64)", "small"),
        ("(x: int|string)", "(x: int)", "small"),
        ("(x: int64)", "(x: int|string)", "large"),
        ("(x: Natural)", "(x: int64)", "small"),
        ("(x: int64)", "(x: Natural)", "number"),
        ("[T](x: T)", "[T: Ordinal](x: T)", "number"),
        ("[T: SomeInteger](x: T)", "[T](x: T)", "number"),
        ("(x: SomeInteger)", "(x: SomeNumber)", "number"),
        ("(x: int)", "(x: varargs[int])", "number"),
        ("(x: varargs[int])", "[T](x: openArray[T])", "@[1]"),
        (
            "(x: int, seps: set[char], n = 0, fold = true)",
            "(x: int, sep: char, n = 0, fold = true)",
            "number, seps = {'a'}, 2, false",
        ),
        (
            "(x: int, y: char, flag: bool)",
            "(x: int, y: char, flag: int)",
            "y = 'a', x = number, true",
        ),
        ("[T](x: openArray[T])", "[T](x: array[3, T])", "[1, 2]"),
        ("[T](x: array[2, T])", "[T](x: openArray[T])", "[1, 2]"),
        ("(x: Base)", "(x: RootObj)", "child"),
        ("[T: Base](x: T)", "(x: Base)", "child"),
        ("(x: var Base)", "(x: Base)", "child"),
        ("(x: Node)", "(x: var Node)", "leaf"),
        ("(x: ref object)", "[T](x: T)", "leaf"),
        ("(x: var int)", "[T](x: T)", "number"),
        ("[T](x: T)", "(x: var int)", "small"),
    ];
    let mut code = "\
type Base = object of RootObj
type Child = object of Base
type Node = ref object of RootObj
type Leaf = ref object of Node
const size = 5
var number: int; var small: int8; var large: int64
var child: Child; var leaf: Leaf
"
    .to_owned();
    let first = code.lines().count() + 1;
    for (number, (better, worse, argument)) in cases.iter().enumerate() {
        code += &format!("proc p{number}{worse} = discard\nproc p{number}{better} = discard\n");
        code += &format!("p{number}({argument})\n");
    }
    let run = resolve(&[("a.nim", &code)]);
    for (number, case) in cases.iter().enumerate() {
        let line = (first + 3 * number + 2) as u32;
        let found = names(&run, "a.nim", line..=line);
        assert!(
            found.contains(&format!("p{number}(+1).")),
            "{case:?} {found}"
        );
    }
}

/// `#=` requires the compiler's target for the last occurrence of the marked name.
/// `#?` also permits an open reference.
#[test]
fn a_name_means_what_the_compiler_takes_it_for() {
    let empty = run(&Nim, &Texts::new(), None);
    for project in include_str!("meanings.txt").split("=== ").skip(1) {
        let (title, files) = project.split_once('\n').expect("a title");
        let files = files.split("==> ").skip(1);
        let files = files.map(|file| file.split_once('\n').expect("a path"));
        let texts = texts(&files.collect::<Vec<_>>());
        let run = run(&Nim, &texts, Some(&empty));
        let mut declared = BTreeMap::new();
        for (path, document) in &run.documents {
            for occurrence in document.occurrences.iter().filter(|one| one.is_definition) {
                let symbol = &document.symbols[occurrence.symbol as usize];
                let line = occurrence.place.start_line + 1;
                declared.insert((path, symbol), format!("{path}:{line}"));
            }
        }
        for (path, text) in &texts {
            for (line, code) in text.lines().enumerate() {
                let Some((code, mark)) = code.split_once(" #") else {
                    continue;
                };
                let (is_certain, mark) = (mark.starts_with('='), &mark[2..]);
                let (name, place) = mark.split_once(' ').expect("a name and a place");
                let column = code.rfind(name).expect("the name");
                let document = &run.documents[path];
                let mut all = document.occurrences.iter();
                let found = all.find(|one| {
                    (one.place.start_line, one.place.start_column) == (line as u32, column as u32)
                });
                let symbol = &document.symbols[found.expect("a link").symbol as usize];
                if symbol.starts_with("frigg open ") {
                    assert!(!is_certain, "{title}, {path}: {code} is open");
                    continue;
                }
                // Look in the current file first because local symbol IDs are file-scoped.
                let mut paths = std::iter::once(path).chain(texts.keys());
                let found = paths.find_map(|path| declared.get(&(path, symbol)));
                assert_eq!(
                    found.map(String::as_str),
                    Some(place),
                    "{title}, {path}: {code}"
                );
            }
        }
    }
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
        texts
            .get(path)
            .filter(|_| !unreadable.contains(&path))
            .cloned()
    };
    let updated = update(
        &Nim,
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
    let (state, summary): (_, Summary) = updated.expect("nothing here can fail");
    Run {
        documents,
        state,
        summary,
    }
}

#[test]
fn a_file_that_nobody_can_read_could_declare_anything() {
    let shapes = "\
type Box* = object
  size*: int
proc one*(x: int): int = 1
proc two*(x: int): int = 1
proc two*(x: string): int = 1
proc each*[T](x: T) = discard two(x)
";
    let code = "\
import std/strutils
import hidden, shapes
discard one(1)
only(2)
hidden.other()
var it: Thing
var box: Box
box.size = 2
box.draw()
";
    let files = [
        ("hidden.nim", ""),
        ("shapes.nim", shapes),
        ("a.nim", code),
        ("sub/nim.cfg", ""),
        (
            "sub/vendor/strutils.nim",
            "proc strip*(s: string): string = s\n",
        ),
        ("sub/b.nim", "import strutils\ndiscard \"a\".strip()\n"),
    ];
    let run = resolve_without(&files, &["hidden.nim", "sub/nim.cfg"]);
    assert_eq!(
        names(&run, "shapes.nim", 6..).replace("shapes.nim/", ""),
        "6: each().[T] ?two each().(x)"
    );
    assert_eq!(
        names(&run, "a.nim", ..),
        "\
1: ?std ?`/` ?strutils
2: hidden.nim/ shapes.nim/
3: shapes.nim/one().
4: ?only
5: hidden.nim/ ?other
6: ?Thing
7: shapes.nim/Box#
8: a.nim/box. shapes.nim/Box#size.
9: a.nim/box. ?draw"
    );
    assert_eq!(names(&run, "sub/b.nim", ..), "1: ?strutils\n2: ?strip");
}

#[test]
fn what_the_code_does_not_settle_stays_open() {
    let other = "\
type Tree* = object
  leaf*: int
proc open*(t: Tree) = discard
proc size*(t: Tree): int = 1
template around*(code: untyped) =
  let inner {.inject.} = 1
  code
macro build*(code: untyped): untyped = code
macro made*(name: untyped): untyped = name
converter toTree*(n: int): Tree = Tree(leaf: n)
";
    let code = "\
import other, pkg/unknown
var tree: Tree
tree.leaf.size.echo
around:
  let mine = inner
  tree.open()
build:
  leaf tree
  mine other
made(created)
created.run()
tree.missing()
let what = anything()
what.leaf = 1
open(what)
proc generic[T](it: T) = it.leaf.run
when defined(windows):
  proc place(): Tree = discard
  type Handle = int
else:
  proc place(): int = 1
  type Handle = Tree
place().leaf
var handle: Handle
handle.leaf = 3
";
    let run = resolve(&[("other.nim", other), ("a.nim", code)]);
    assert_eq!(
        names(&run, "a.nim", ..)
            .replace("other.nim/", "o/")
            .replace("a.nim/", ""),
        "\
1: o/
2: o/Tree#
3: tree. o/Tree#leaf. ?size
4: o/around!
5: ?inner
6: tree. o/open().
7: o/build!
8: ?leaf tree.
9: ?mine
10: o/made! ?created
11: ?created
12: tree.
14: what. ?leaf
15: ?open what.
16: generic().[T] generic().(it) ?leaf
18: o/Tree#
22: o/Tree#
23: place(). ?leaf
24: ?Handle
25: handle. ?leaf"
    );
}

#[test]
fn a_module_knows_its_own_name() {
    let vals = "\
type Conf* = object
  port*: string
const config* = Conf(port: \"b\")
proc show(a: int): int = a
proc show*(a: string): int = 1
";
    let config = "\
import vals
const port = \"a\"
type Here = object
  size: int
proc run(a: int): int = a
proc run*(a: string): int = 1
var x: config.Here
echo config.port, config.run(1), config.run(\"a\")
";
    let own = "\
import vals {.all.}
let own = Conf(port: \"c\")
const port = 1
echo own.port, vals.show(2), vals.show(\"b\")
";
    let run = resolve(&[("vals.nim", vals), ("config.nim", config), ("own.nim", own)]);
    // A local value shadows a module name; an imported value does not.
    assert_eq!(
        names(&run, "config.nim", 7..).replace("config.nim/", "c/"),
        "7: c/ c/Here#\n8: c/ c/port. c/ c/run(). c/ c/run(+1)."
    );
    assert_eq!(
        names(&run, "own.nim", 4..).replace("vals.nim/", "v/"),
        "4: own.nim/own. v/Conf#port. v/ v/show(). v/ v/show(+1)."
    );
}

#[test]
fn default_values_are_part_of_what_a_routine_takes() {
    let code = "\
type Mode = enum fast, slow
type size = int
const usual = slow
const a = \"text\"
proc go(n: string, mode = usual) = discard
proc go(n: string, count: int) = discard
template at(mode = usual) = discard
template at(name: string) = discard
go(\"x\", fast)
go(\"x\", 1)
at(slow)
at(\"x\")
proc one(a: int, b = a) = discard
template two(a: int, b = a) = discard
proc three(a, b = a) = discard
proc four(size: string, other: size): size = other
proc five[usual](x: usual, y = usual) = discard
";
    let run = resolve(&[("a.nim", code)]);
    assert_eq!(
        names(&run, "a.nim", 9..).replace("a.nim/", ""),
        "\
9: go(). Mode#fast.
10: go(+1).
11: at! Mode#slow.
12: at[1]!
13: one().(a)
14: two!(a)
15: a.
16: size# size# four().(other)
17: five().[usual] five().[usual]"
    );
}

/// External overloads and platform-specific imports can both leave references open.
#[test]
fn what_other_modules_could_have_stays_open() {
    let place = "type Place* = object\n  port*: int\n";
    let code = "\
import pkg/unknown
when defined(windows):
  import windows
else:
  import posix
type Own = object
proc value(n: typeof(nil)) = discard
proc value(n: Own) = discard
proc value(n: bool) = discard
value(\"text\")
value(Own())
var place: Place
echo Place(port: 1), place.port
";
    let files = [
        ("windows.nim", place),
        ("posix.nim", place),
        ("a.nim", code),
    ];
    let run = resolve(&files);
    assert_eq!(
        names(&run, "a.nim", 10..).replace("a.nim/", ""),
        "10: ?value\n11: value(+1). Own#\n12: ?Place\n13: ?Place ?port place. ?port"
    );
}

/// Alternate file contents for incremental dependency checks.
const PARTS: &[(&str, &[&[&str]])] = &[
    (
        "app.nimble",
        &[&["srcDir = \"src\"\n", "srcDir = \"lib\"\n"]],
    ),
    ("nim.cfg", &[&["--path:\"lib\"\n", "--path:\"src\"\n"]]),
    (
        "lib/shapes.nim",
        &[&[
            "type Shape* = object\n  size*: string\n",
            "proc draw*() = discard\n",
        ]],
    ),
    (
        "src/shapes.nim",
        &[
            &[
                "import colors\n",
                "import colors, pkg/unknown\n",
                "from colors import Color\n",
            ],
            &[
                "export colors\n",
                "export Color\n",
                "export colors except red\n",
            ],
            &["include parts\n"],
            &[
                "type Shape* = ref object of RootObj\n  color*: Color\n  size*: int\n",
                "type Shape* = object\n  size*: Color\n",
                "type\n  Real = object\n    size*: int\n  Shape* = Real\n",
                "type Shape*[T] = object\n  color*: T\n  size: T\n",
            ],
            &[
                "type Mood* = enum calm, wild\n",
                "type Mood* {.pure.} = enum calm, red\n",
            ],
            &[
                "proc draw*(s: Shape): Shape = s\n",
                "template draw*(s: untyped): untyped = s\n",
                "macro draw*(s: untyped): untyped = s\n",
            ],
            &[
                "proc draw*(n: int): Color = red\n",
                "proc draw*(n: string, m = 1): string = n\n",
            ],
            &["converter toShape*(n: int): Shape = Shape(size: n)\n"],
            &[
                "const best* = draw(1)\n",
                "let best* = Shape()\n",
                "var best*: Mood\n",
            ],
            &[
                "when defined(js):\n  proc pick*(): Color = red\nelse:\n  proc pick*(): Shape = Shape()\n",
            ],
            &[
                "iterator all*(s: Shape): Color = yield red\n",
                "iterator all*(s: Shape): Shape = yield s\n",
            ],
            &["template within*(code: untyped) =\n  let given {.inject.} = Shape()\n  code\n"],
            &[
                "proc tint*(it = best): Color = red\nproc tint*(it: string): Shape = Shape()\n",
                "proc tint*(it = shapes.draw(1)): Color = red\nproc tint*(it: Color): Shape = Shape()\n",
            ],
        ],
    ),
    (
        "src/parts.nim",
        &[
            &[
                "proc hidden(s: int): int = s\n",
                "proc hidden*(): Color = red\n",
            ],
            &["type Part* = object\n  inside*: Shape\n"],
        ],
    ),
    (
        "src/colors.nim",
        &[
            &[
                "type Color* = enum red, green\n",
                "type Color* = object\n  red*: int\n",
                "type Color* = distinct int\nconst red* = Color(1)\n",
            ],
            &[
                "proc mix*(a, b: Color): Color = a\n",
                "proc mix*[T](a, b: T): T = a\n",
            ],
            &[
                "proc size*(c: Color): int = 1\n",
                "import shapes\nproc size*(c: Shape): int = 1\n",
            ],
        ],
    ),
    (
        "src/main.nim",
        &[
            &[
                "import shapes\n",
                "import shapes except draw\n",
                "import shapes as s\n",
                "import shapes {.all.}\n",
            ],
            &["import colors\n", "import ./colors\nimport pkg/other\n"],
            &[
                "let one = best\necho one.size, one.color\n",
                "var one: Shape\none.size = 1\n",
                "let one = draw(1)\n",
            ],
            &["discard draw(one).size\ndraw(3).mix(red).size.echo\n"],
            &[
                "for it in one.all: echo it.size, it.color\n",
                "for it in all(best): it.draw\n",
            ],
            &[
                "pick().size.echo\npick().draw\n",
                "tint(best).size.echo\ntint(red).draw\n",
            ],
            &["within:\n  echo given.size\n"],
            &[
                "type Mine = ref object of Shape\n  own: Part\nvar mine: Mine\nmine.own.inside.size = 1\nmine.color.size\n",
            ],
            &["echo hidden(), calm, Mood.red, Mood.calm, red\n"],
            &["proc run[T: Shape](it: T): auto = it.draw\nrun(one).size.echo\n"],
        ],
    ),
];

fn project() -> Texts {
    let files = PARTS.iter().map(|(path, parts)| {
        let text = parts.iter().map(|variants| variants[0]).collect::<String>();
        ((*path).to_owned(), text)
    });
    files.collect()
}

#[test]
fn an_edit_leads_to_the_same_as_a_fresh_run() {
    check::edits(&Nim, PARTS, 3);
}

#[test]
fn code_that_only_moves_changes_nothing_elsewhere() {
    let mut texts = project();
    texts.retain(|path, _| path.ends_with(".nim"));
    check::moves(&Nim, &texts);
}

#[test]
fn an_unreadable_file_could_contain_anything() {
    check::unreadable_files(&Nim, &project(), &[]);
}

#[test]
fn broken_code_and_states_are_survived() {
    check::broken_code(&Nim, &project(), 15);
    check::broken_states(&Nim, &project(), 8);
}

/// Repeated scans over comments must consume budget even when they find no names.
#[test]
fn many_names_between_many_comments_reach_the_limit() {
    let (names, comments) = ("a,".repeat(12_000), "#[]#".repeat(6_000));
    let head = "template t(a: untyped) =\n";
    for code in [
        format!("{head}  for {names}a in {comments} b: discard\n"),
        format!("{head}  f(q {comments} => (var {names}a: int))\n"),
    ] {
        let run = run(&Nim, &texts(&[("a.nim", &code)]), None);
        assert_eq!(run.summary.unfinished, 1);
    }
}

fn nested(before: &str, open: &str, inner: &str, close: &str, after: &str, depth: usize) -> Texts {
    let code = format!(
        "{before}{}{inner}{}{after}",
        open.repeat(depth),
        close.repeat(depth)
    );
    texts(&[("other.nim", OTHER), ("nested.nim", &code)])
}

/// Competing targets expose false links when resolution hits the nesting limit.
const OTHER: &str = "\
type Point* = object
  x*: ref Point
  y*: seq[Point]
proc id*(it: Point): Point = it
proc id*(it: string): string = it
proc w*(it: Point): ref Point = it.x
proc w*(it: string): int = 1
template same*(it: untyped): untyped = it
";

const START: &str = "\
import other
type Mine = object
  x: ref Mine
  y: int
proc id(it: Mine): Mine = it
proc w(it: Mine): Mine = it
proc `&`(one, other: Mine): Mine = one
var a: Mine
var b: Point
";

#[test]
fn what_is_nested_too_deep_stays_open() {
    let check = |before: &str, open: &str, inner: &str, close: &str, after: &str| {
        let before = format!("{START}{before}");
        check::nesting(&Nim, |depth| {
            nested(&before, open, inner, close, after, depth)
        });
    };
    // Each expression depends on the innermost type.
    check("discard w(", "id(", "a", ")", ").y\n");
    check("discard a", ".x[]", "", "", ".y\n");
    check("discard ", "w a.", "id", "", "\n");
    check("let c =\n  ", "same(", "b", ").x[]", "\nc.y.add b\n");
    check("let c =\n  ", "(b, ", "a", ")", "\nc[1].y\n");
    check("let c =\n  ", "a & ", "a", "", "\nc.y\n");
    check("let c =\n  ", "(if true: ", "a", " else: a)", "\nc.y\n");
    check("var c:\n  ", "seq[", "Point", "]", "\nc.id\n");
    check("var c:\n  ", "tuple[a: ", "Point", "]", "\nc.id\n");
    let head = "import std/[sugar, with]\nvar c = a\n";
    check(&format!("{head}discard "), "dup(c, ", "id", ")", "\n");
    check(head, "with(c, ", "id", ")", "\n");
    check("proc late() {.", "id(", "a", ")", ".} = discard\n");
}

/// Macro and pragma arguments can nest arbitrarily, and type references can cycle.
#[test]
fn no_recursion_ends_the_process() {
    let depth = 150_000;
    let cases = [
        ("discard ", "dup(a, ", "a", ")", "\n"),
        ("", "with(a, ", "a", ")", "\n"),
        ("proc f() {.a", "()", "", "", ".} = discard\n"),
        ("{.push", "(push", "", ")", ".}\n"),
    ];
    for (before, open, inner, close, after) in cases {
        let before = format!("import std/[sugar, with]\n{START}{before}");
        let texts = nested(&before, open, inner, close, after, depth);
        assert!(run(&Nim, &texts, None).documents.contains_key("nested.nim"));
    }
    let own = "\
type
  A = ref A
  B = ptr C
  C = seq[B]
  D[T] = ref D[D[T]]
  E = E | int
  F = object of F
proc f(a: A, b: B): int = 1
proc f(c: C, e: E): int = 1
proc f[T](d: D[T], f: F): int = 1
proc g(a: A, b: B, c: C, d: D, e: E, f: F) =
  discard f(a, b) + f(c, e) + f(d, f)
  a[].x = b[0].y + f.z
";
    resolve(&[("a.nim", own)]);
}
