//! Incremental invalidation, state validation and bounded resolution on Blood sources.

use std::collections::BTreeMap;

use frigg_scip_codec::reader::{ScipDocumentReader, ScipIndexReader, ScipKindRecord};

use super::super::MAX_DECLARATIONS;
use super::*;
#[derive(Debug, Clone, PartialEq)]
struct Run {
    documents: BTreeMap<String, Vec<u8>>,
    state: Vec<u8>,
}

/// `None` simulates read failure. Length-only signatures exercise same-size collisions.
fn run(files: &[(&str, Option<&str>)], earlier: Option<&Run>) -> (Run, Summary) {
    let texts = files.iter().copied().collect::<BTreeMap<_, _>>();
    let read = |path: &str| texts[path].map(str::to_owned);
    run_with(&texts, &read, earlier)
}

fn run_with(
    texts: &BTreeMap<&str, Option<&str>>,
    read: ReadText<'_>,
    earlier: Option<&Run>,
) -> (Run, Summary) {
    let files = texts
        .iter()
        .filter(|(path, _)| Blood.role_of(path).is_some());
    let files = files.map(|(path, text)| {
        let bytes = text.map_or(0, str::len) as u64;
        File {
            path: (*path).to_owned(),
            bytes,
            signature: bytes,
        }
    });
    let files = files.collect::<Vec<_>>();
    let mut documents = BTreeMap::<String, _>::new();
    let state = earlier.map(|earlier| &*earlier.state);
    let updated = Blood.update(2, &files, read, state, &mut |path, document| {
        if let Some((previous, _)) = documents.last_key_value() {
            assert!(
                previous.as_str() < path,
                "documents must arrive in path order"
            );
        }
        let document = document.or_else(|| earlier?.documents.get(path).cloned());
        let document = document.expect("a document that is kept should be there");
        documents.insert(path.to_owned(), document);
        Ok(())
    });
    let (state, summary) = updated.expect("nothing here can fail");
    if let Some(earlier) = earlier.filter(|_| summary.is_unchanged) {
        documents.clone_from(&earlier.documents);
    }
    (Run { documents, state }, summary)
}

type Point = (i64, i64);
type Site = (Point, String, i64);

fn sites_in(source: &str) -> Vec<Site> {
    let (index, summary) = run(&[("main.blood", Some(source))], None);
    assert_eq!(summary.unfinished, 0);
    document_sites(&index.documents["main.blood"])
}

fn read_document(bytes: &[u8]) -> ScipDocumentReader<'_> {
    let (_, parts) = ScipIndexReader::new(io::Cursor::new(bytes), bytes.len())
        .find_documents(1)
        .expect("a valid SCIP index");
    ScipDocumentReader::new(&bytes[parts[0].clone()], parts[0].start)
}

fn document_sites(bytes: &[u8]) -> Vec<Site> {
    read_document(bytes)
        .occurrences()
        .map(|site| {
            let site = site.expect("a valid occurrence");
            let at = site.range.values().expect("a valid range");
            (
                (at[0] + 1, at[1] + 1),
                site.symbol.into_owned(),
                site.symbol_roles,
            )
        })
        .collect()
}

/// These fixtures check project definitions on line one and locals below it.
fn uses_of(sites: &[Site], definition: Point) -> Vec<Point> {
    let (_, symbol, _) = sites
        .iter()
        .find(|(at, _, roles)| {
            *at == definition && *roles == i64::from(SCIP_SYMBOL_ROLE_DEFINITION)
        })
        .expect("the declaration should have a definition occurrence");
    assert_eq!(symbol.starts_with("local "), definition.0 != 1);
    sites
        .iter()
        .filter_map(|(at, name, roles)| (name == symbol && *roles == 0).then_some(*at))
        .collect()
}

#[test]
fn local_assignments_and_shorthand_keep_their_scoped_targets() {
    let source = r#"struct Globals { durable: bool, lock_timeout_ms: u64 }
fn parse(args: [str]) -> Globals {
    let durable = true
    let lock_timeout_ms: u64 = 0
    while args.len() > 0 {
        if args[0] == "on" {
            durable = args[1] == "durable"
            lock_timeout_ms += 1
        }
        let durable = durable
        let _ = "$durable"
    }
    Globals { durable, lock_timeout_ms }
}
fn show(g: Globals, durable: bool) -> bool {
    if g.durable { g.durable } else { durable }
}
"#;
    let sites = sites_in(source);
    let uses = |definition| uses_of(&sites, definition);
    // The initializer reads the outer binding; the interpolation reads the inner one.
    assert_eq!(uses((3, 9)), [(7, 13), (10, 23), (13, 15)]);
    assert_eq!(uses((4, 9)), [(8, 13), (13, 24)]);
    assert_eq!(uses((10, 13)), [(11, 19)]);
    assert_eq!(uses((15, 21)), [(16, 39)]);
    assert_eq!(uses((1, 18)), [(13, 15), (16, 10), (16, 22)]);
    assert!(!sites.iter().any(|(at, _, _)| *at == (7, 35)));
}

#[test]
fn consecutive_assertions_keep_each_constructor_field_owner() {
    let models = "namespace shapes
pub struct Row { cells: [u8; 1] = [0; 1] }
pub struct Grid { cells: [u8; 2] = [0; 2], cols: [u8; 3] = [0; 3] }
";
    let checks = r#"namespace shapes
test "widths" {
    assert Row {}.cells.len() == 1
    assert Grid {}.cells.len() == 2
    assert Grid {}.cols.len() == 3
    assert Missing {}.cols.len() == 3
    assert Row {}.cols.len() == 3
    assert Grid; {}.cols.len() == 3
}
"#;
    let files = [
        ("models.blood", Some(models)),
        ("tests.blood", Some(checks)),
    ];
    let (index, summary) = run(&files, None);
    assert_eq!(summary.unfinished, 0);
    let sites = document_sites(&index.documents["tests.blood"]);
    // The rest of the chain sees the field's array type, not an unknown receiver.
    assert!(sites.contains(&((4, 26), Blood.outside_symbol("len"), 0)));
    // Missing and Row cannot borrow Grid's unique field. A semicolon ends the assertion.
    let fields = sites.into_iter().filter(|site| {
        matches!(
            site.0,
            (3, 19) | (4, 20) | (5, 20) | (6, 23) | (7, 19) | (8, 21)
        )
    });
    assert_eq!(
        fields.collect::<Vec<_>>(),
        [
            ((3, 19), "frigg blood . . shapes/Row#cells.".into(), 0),
            ((4, 20), "frigg blood . . shapes/Grid#cells.".into(), 0),
            ((5, 20), "frigg blood . . shapes/Grid#cols.".into(), 0),
            ((6, 23), Blood.open_symbol("cols"), 0),
            ((7, 19), Blood.open_symbol("cols"), 0),
        ]
    );
}

#[test]
fn unresolved_members_stay_open_without_a_same_named_project_item() {
    let sites = sites_in(
        "struct Row { key: u32 }
fn inspect(row: Row) {
    row.missing().key
    unknown.tail()
    Row.unavailable()
    row.key.popcount()
    vendor.External()
    vendor.Option { limit: row.key }
    Row { extra: 1, key: 2 }
    try { task()? } catch { vendor.Error { kind: .Timeout, .. } => return }
}
",
    );
    let open = sites
        .iter()
        .filter(|(_, name, _)| name.starts_with(OPEN_PREFIX));
    assert_eq!(
        open.cloned().collect::<Vec<_>>(),
        [
            ((3, 9), Blood.open_symbol("missing"), 0),
            ((3, 19), Blood.open_symbol("key"), 0),
            ((4, 13), Blood.open_symbol("tail"), 0),
            ((5, 9), Blood.open_symbol("unavailable"), 0),
            ((8, 21), Blood.open_symbol("limit"), 0),
            ((9, 11), Blood.open_symbol("extra"), 0),
            ((10, 44), Blood.open_symbol("kind"), 0),
        ]
    );
    assert_eq!(uses_of(&sites, (1, 14)), [(6, 9), (8, 32), (9, 21)]);
    assert!(sites.contains(&((6, 13), Blood.outside_symbol("popcount"), 0)));
    assert!(sites.contains(&((7, 12), Blood.outside_symbol("External"), 0)));
}

#[test]
fn lenders_use_the_whole_parameter_list_without_capturing_fields_or_shadows() {
    let sites = sites_in(
        "struct Pair { key: u64 }
fn pick(key: |u64| -> u64 from { key, sc }, sc: Pair) -> view u64 from { sc } {
    let key = key(sc.key)
    let p = Pair { key: key }
    sc.key
}
trait Lend { fn both(a: Pair, b: Pair) -> view Pair from a, b }
",
    );
    let uses = |definition| uses_of(&sites, definition);
    assert_eq!(uses((2, 9)), [(2, 34), (3, 15)]);
    assert_eq!(uses((2, 45)), [(2, 39), (2, 74), (3, 19), (5, 5)]);
    assert_eq!(uses((1, 15)), [(3, 22), (4, 20), (5, 8)]);
    assert_eq!(uses((3, 9)), [(4, 25)]);
    assert_eq!(uses((7, 22)), [(7, 58)]);
    assert_eq!(uses((7, 31)), [(7, 61)]);
}

#[test]
fn lenders_never_fall_back_to_an_unrelated_binding() {
    let sites = sites_in(
        "const other: u64 = 1
layer L(outer: u64): Ops {
    fn apply(f: |u64| -> u64 from { outer, other }) -> u64 { f(outer) }
}
fn bad<T>(x: u64, f: Vec<|u64| -> u64 from { x }>) -> u64 from { T, other, x.key } { x }
fn twice(x: u64, x: u64) -> u64 from x { 0 }
",
    );
    assert_eq!(uses_of(&sites, (2, 9)), [(3, 64)]);
    assert_eq!(uses_of(&sites, (5, 11)), [(5, 86)]);
    for at in [
        (3, 37),
        (3, 44),
        (5, 46),
        (5, 66),
        (5, 69),
        (5, 76),
        (5, 78),
        (6, 38),
    ] {
        assert!(!sites.iter().any(|site| site.0 == at), "{at:?}");
    }
}

#[test]
fn quote_match_splices_read_the_generator_not_the_guard() {
    let sites = sites_in(
        "fn fallback() -> u64 { 0 }
fn derive_tokens(ready: bool) {
    let zero = 0
    if ready {
        let arms = []
        let k = 1
        let spelling = quote { match $k { ..$arms } }
        quote { match $k { 0 if ready => $zero, ..$arms, _ => $(fallback()) } }
    }
}
",
    );
    assert_eq!(uses_of(&sites, (6, 13)), [(7, 39), (8, 24)]);
    assert_eq!(uses_of(&sites, (5, 13)), [(7, 46), (8, 52)]);
    assert_eq!(uses_of(&sites, (3, 9)), [(8, 43)]);
    assert_eq!(uses_of(&sites, (1, 4)), [(8, 65)]);
    assert_eq!(uses_of(&sites, (2, 18)), [(4, 8)]);
}

#[test]
fn quote_splices_keep_template_names_and_ordinary_holes_inert() {
    let sites = sites_in(
        r#"struct Row { name: str }
fn render(row: Row, k: u64) {
    let _ = quote { let k: u64 = 1; $row.name(k, $k, $row.$(row.name)) }
    let _ = quote { "$k $$k $name ${$k}" } // $k
    let _ = quote { $($k) + $($k: u64) + $(quote { $k }) }
    let _ = $name
    let _ = $k: u64
    let _ = quote { $k: u64 }
    let _ = quote { $(unknown.name) }
    k
}
const name: str = ""
"#,
    );
    assert_eq!(
        uses_of(&sites, (2, 21)),
        [(3, 51), (4, 38), (5, 53), (10, 5)]
    );
    assert_eq!(uses_of(&sites, (2, 11)), [(3, 38), (3, 55), (3, 61)]);
    assert_eq!(uses_of(&sites, (1, 14)), [(3, 65)]);
    // Only the generator's unresolved member is open, not the template or hole names.
    assert!(sites.contains(&((9, 31), Blood.open_symbol("name"), 0)));
    assert!(
        !sites
            .iter()
            .any(|(at, _, _)| matches!(at, (3, 25 | 42) | (4, 30) | (6, 14)))
    );
}

#[test]
fn catch_shorthand_links_the_field_and_binds_only_in_its_arm() {
    let source = r#"struct Error { code: str, line: u64 = 0 }
fn exit_code(s: str) -> u64 { 2 }
fn import2(code: str) fails { Error } {
    try { fail Error { code } } catch {
        Error { code, .. } if code != "" => {
            if exit_code(code) == 2 { fail Error { code, line: 1 } }
        }
        _ => { let _ = exit_code(code) }
    }
    let _ = exit_code(code)
}
"#;
    let sites = sites_in(source);
    // The pattern defines a local for the guard, call and constructor shorthand.
    assert_eq!(uses_of(&sites, (5, 17)), [(5, 31), (6, 26), (6, 52)]);
    // Both the pattern and the constructors still refer to Error.code.
    assert_eq!(uses_of(&sites, (1, 16)), [(4, 24), (5, 17), (6, 52)]);
    // The guarded expression, sibling arm and following statement see the parameter.
    assert_eq!(uses_of(&sites, (3, 12)), [(4, 24), (8, 34), (10, 23)]);
}

#[test]
fn catch_clone_uses_the_failure_type_of_the_guarded_call() {
    let api = "namespace jobs;
pub struct Problem { step: str }
pub struct Input { step: u64 }
pub fn build_step() -> Input fails { Problem }
";
    let scheduler = r#"namespace jobs;

fn run_step() -> u64 fails { Problem } {
    let input = try { build_step()? } catch {
        err => {
            let failed = err.clone()
            failed.step = "build"
            fail failed
        },
    }
    input.step
}
"#;
    let scheduler = ("scheduler.blood", Some(scheduler));
    let (index, summary) = run(&[("api.blood", Some(api)), scheduler], None);
    assert_eq!(summary.unfinished, 0);
    let sites = document_sites(&index.documents["scheduler.blood"]);
    assert_eq!(uses_of(&sites, (5, 9)), [(6, 26)]);
    assert!(sites.contains(&((6, 30), Blood.outside_symbol("clone"), 0)));
    assert_eq!(uses_of(&sites, (6, 17)), [(7, 13), (8, 18)]);
    let problem = "frigg blood . . jobs/Problem#step.";
    let input = "frigg blood . . jobs/Input#step.";
    let definitions = document_sites(&index.documents["api.blood"]);
    assert!(definitions.contains(&((2, 22), problem.into(), 1)));
    let fields = sites
        .into_iter()
        .filter(|site| matches!(site.0, (7, 20) | (11, 11)));
    assert_eq!(
        fields.collect::<Vec<_>>(),
        [((7, 20), problem.into(), 0), ((11, 11), input.into(), 0)]
    );

    // The caller's own `fails` clause cannot disambiguate the callee's failures.
    for failures in [
        "fails { Problem, Input }",
        "fails { Problem, Missing }",
        "fails { Problem } fails { Input }",
    ] {
        let changed = api.replace("fails { Problem }", failures);
        let files = [("api.blood", Some(&*changed)), scheduler];
        let (updated, _) = run(&files, Some(&index));
        assert!(updated == run(&files, None).0);
        let sites = document_sites(&updated.documents["scheduler.blood"]);
        let write = sites.into_iter().filter(|site| site.0 == (7, 20));
        assert_eq!(
            write.collect::<Vec<_>>(),
            [((7, 20), Blood.open_symbol("step"), 0)]
        );
    }
}

#[test]
fn catch_tracks_propagation_only_inside_its_guard() {
    let sites = sites_in(
        "struct Problem { step: u64 }
struct Input { step: u64 }
fn build() -> u64 fails { Problem }
fn read() -> u64 fails { Input }
fn check() {
    try { read()?; build()? } catch { err => err.step }
    try {
        try { read()? } catch { err => err.step }
        let f = |n: u64| read()?
        read() ?? 0
        build()?
    } catch { err => err.step }
}
",
    );
    assert!(sites.contains(&((6, 50), Blood.open_symbol("step"), 0)));
    assert!(sites.contains(&((8, 44), "frigg blood . . Input#step.".into(), 0)));
    assert_eq!(uses_of(&sites, (1, 18)), [(12, 26)]);
}

#[test]
fn nested_is_shorthand_shadows_only_in_the_then_branch() {
    let sites = sites_in(
        "enum Cache { Some { value: str }, None }
fn read_launch(home: str, key: str) -> Cache { .None }
fn launch(value: str, home: str, key: Option<str>, saved: Option<str>) {
    if key is .Some { value } {
        if read_launch(home, value) is .Some { value } {
            let entry = value
        } else { let _ = value }
    } else { let _ = value }
    if saved is .Some { value } {
        remember_launch(home, value)
    }
    let _ = value
}
fn remember_launch(home: str, key: str) { }
",
    );
    // The inner scrutinee and its else see the outer binding, not the shadow.
    assert_eq!(uses_of(&sites, (4, 23)), [(5, 30), (7, 26)]);
    assert_eq!(uses_of(&sites, (5, 48)), [(6, 25)]);
    assert_eq!(uses_of(&sites, (9, 25)), [(10, 31)]);
    assert_eq!(uses_of(&sites, (3, 11)), [(8, 22), (12, 13)]);
    // The inner shorthand also references the variant field.
    assert_eq!(uses_of(&sites, (1, 21)), [(5, 48)]);
}

#[test]
fn nested_match_shorthand_shadows_only_in_the_guard_and_body() {
    let source = r#"struct Error { que: str }
fn importa(move item: Result<u64, Error>, que: str) fails { Error } {
    match move item {
        .Err(Error { que }) if que != "" => {
            let motivo = "$que"
            fail Error { que: motivo }
        }
        _ => { let _ = "$que" }
    }
    let _ = "$que"
}
"#;
    let sites = sites_in(source);
    assert_eq!(uses_of(&sites, (4, 22)), [(4, 32), (5, 28)]);
    assert_eq!(uses_of(&sites, (1, 16)), [(4, 22), (6, 26)]);
    assert_eq!(uses_of(&sites, (2, 43)), [(8, 26), (10, 15)]);
}

#[test]
fn or_patterns_share_locals_by_name_only_within_the_arm() {
    let sites = sites_in(
        "enum Expr { A { expr: u64, line: u64 }, B { expr: u64, line: u64 } }
fn read(x: Expr, value: u64) -> u64 {
    match x {
        Expr.A { expr: value, line } | Expr.B { line, expr: value } if line > 0 => value
        Expr.A { expr: value, .. } => value
        _ => value
    }
}
",
    );
    // Both spellings are definitions, even when the binding order changes.
    for column in [24, 61] {
        assert_eq!(uses_of(&sites, (4, column)), [(4, 84)]);
    }
    for column in [31, 49] {
        assert_eq!(uses_of(&sites, (4, column)), [(4, 72)]);
    }
    // The shorthand still refers to each variant's own field.
    assert_eq!(uses_of(&sites, (1, 28)), [(4, 31)]);
    assert_eq!(uses_of(&sites, (1, 56)), [(4, 49)]);
    assert_eq!(uses_of(&sites, (5, 24)), [(5, 39)]);
    assert_eq!(uses_of(&sites, (2, 18)), [(6, 14)]);
}

#[test]
fn nested_let_shorthand_shadows_only_after_the_initializer_and_else() {
    let source = r#"struct Row { name: str, size: u64 }
fn find(name: str) -> Option<Row> { .None }
fn load(name: str) -> str {
    let .Some(Row { name, size: n }) = find(name) else { return name }
    if n == 0 { return name }
    name
}
"#;
    let sites = sites_in(source);
    assert_eq!(uses_of(&sites, (3, 9)), [(4, 45), (4, 65)]);
    assert_eq!(uses_of(&sites, (4, 21)), [(5, 24), (6, 5)]);
    assert_eq!(uses_of(&sites, (1, 14)), [(4, 21)]);
    assert_eq!(uses_of(&sites, (4, 33)), [(5, 8)]);
    assert_eq!(uses_of(&sites, (1, 25)), [(4, 27)]);
}

#[test]
fn attribute_keys_follow_only_the_trait_deriver_schema() {
    let derive = "namespace blood;
pub struct TokenAttrs { pub spell: str }
@deriver(derive_tokens, attrs: TokenAttrs)
pub trait Tokens { }
pub fn derive_tokens() { }
";
    // The unqualified schema is relative to the trait, not the site of the key.
    let kinds = r#"namespace syntax;
struct TokenAttrs { spell: str }
@derive(blood.Tokens)
pub enum ContextWord {
    @blood.Tokens(spell: "in") In
    @blood.Tokens(spell: "where") Where
    @blood.Tokens(unknown: "from") From
}
"#;
    let kinds = ("kinds.blood", Some(kinds));
    let files = [("derive.blood", Some(derive)), kinds];
    let (index, summary) = run(&files, None);
    assert_eq!(summary.unfinished, 0);
    let sites = document_sites(&index.documents["kinds.blood"]);
    let line = sites.iter().filter(|(at, _, _)| at.0 == 6);
    let line = line.map(|(at, symbol, roles)| (at.1, symbol.as_str(), *roles));
    // The key is a field use, the literal has no occurrence, and the variant defines itself.
    assert_eq!(
        line.collect::<Vec<_>>(),
        [
            (12, "frigg blood . . blood/Tokens#", 0),
            (19, "frigg blood . . blood/TokenAttrs#spell.", 0),
            (35, "frigg blood . . syntax/ContextWord#Where.", 1),
        ]
    );
    assert!(sites.contains(&((7, 19), Blood.open_symbol("unknown"), 0)));

    // A change to either declaration must invalidate the unchanged use site.
    for changed in [
        derive.replace(", attrs: TokenAttrs", ""),
        derive.replace(
            "attrs: TokenAttrs",
            "attrs: TokenAttrs, attrs: syntax.TokenAttrs",
        ),
        derive.replace("pub spell", "pub label_text"),
    ] {
        let files = [("derive.blood", Some(&*changed)), kinds];
        let (updated, _) = run(&files, Some(&index));
        assert!(updated == run(&files, None).0);
        let sites = document_sites(&updated.documents["kinds.blood"]);
        assert!(sites.contains(&((6, 19), Blood.open_symbol("spell"), 0)));
    }
}

#[test]
fn a_parameter_attribute_key_and_its_value_have_separate_targets() {
    let sites = sites_in(
        r#"struct Options { key: str }
@deriver(build, attrs: Options) trait Write { }
fn build() { }
fn emit(@Write(key: key) x: u64) { }
const key: str = "text"
"#,
    );
    assert_eq!(uses_of(&sites, (1, 18)), [(4, 16)]);
    assert!(sites.contains(&((4, 21), "frigg blood . . key.".into(), 0)));
}

#[test]
fn new_declarations_invalidate_external_names_in_unchanged_files() {
    let main = "namespace shop

fn main(n: u64, tag: image.Tag) {
    let _ = codec.Wire_for_Line(n)
    let _ = shop.codec.Wire_for_Tag(n)
    let _ = u64.MAX + u64.wrapping_add(n, 1)
    let _ = str.len(\"a\")
}
";
    let standard = "namespace std.u64\npub const MAX: u64 = 9\n\nnamespace std.text\npub fn len(s: str) -> u64 { 0 }\n";
    // The namespace exceeds the name budget, but `Tag` may still be local to the project.
    let long = format!("namespace {}\nstruct Tag {{ }}\n", "n".repeat(300));
    let main = ("main.blood", Some(main));
    let (alone, _) = run(&[main], None);
    for other in ["namespace shop.codec\nfn load() { }\n", standard, &long] {
        let files = [main, ("other.blood", Some(other))];
        let (expected, _) = run(&files, None);
        assert!(expected.documents["main.blood"] != alone.documents["main.blood"]);
        assert!(run(&files, Some(&alone)).0 == expected, "{other}");
    }
}

#[test]
fn a_file_with_too_many_declarations_is_like_one_that_nobody_can_read() {
    let main = "fn main(e: E) { helper() e.f() start() }\nfn helper() { }\n";
    let resolved = |variants: usize| {
        let large = format!("fn start() {{ }}\nenum E {{ {} }}\n", "A,".repeat(variants));
        let files = [("large.blood", Some(&*large)), ("main.blood", Some(main))];
        let (first, summary) = run(&files, None);
        assert_eq!(run(&files, Some(&first)).0, first);
        (
            first.documents.keys().cloned().collect(),
            summary.unfinished,
        )
    };
    let both = ["large.blood", "main.blood"].map(str::to_owned);
    // Reserve two declarations for the function and enum themselves.
    assert_eq!(resolved(MAX_DECLARATIONS - 2), (both.to_vec(), 0));
    assert_eq!(resolved(MAX_DECLARATIONS - 1), (both[1..].to_vec(), 1));
}

/// Exceeds the stored type depth without invalidating the containing file.
fn with_deep_type(text: &str) -> String {
    let deep = "Vec<".repeat(45) + "u8" + &">".repeat(45);
    format!("{text}fn deep(a: {deep}) {{ }}\n")
}

#[test]
fn a_run_resolves_only_what_can_have_changed() {
    let [user, helper] = ["fn main() { helper() }\n", "fn helper() { }\n"].map(with_deep_type);
    let files = [("a.blood", Some(&*user)), ("lib/b.blood", Some(&*helper))];
    let (first, summary) = run(&files, None);
    assert_eq!((summary.files, summary.read, summary.resolved), (2, 2, 2));

    let (again, summary) = run(&files, Some(&first));
    assert!(summary.is_unchanged && again == first);

    // Moving a definition within its file must not invalidate callers.
    let moved = format!("\n{helper}");
    let moved = [files[0], ("lib/b.blood", Some(&*moved))];
    let (after, summary) = run(&moved, Some(&first));
    assert!(!summary.is_unchanged);
    assert_eq!((summary.files, summary.read, summary.resolved), (2, 1, 1));
    assert!(after == run(&moved, None).0);

    // A new package boundary changes `helper`'s identity without changing its text.
    let packages = [files[0], files[1], ("lib/package.blood", Some(""))];
    let (package, _) = run(&packages, Some(&first));
    assert!(package.documents != first.documents);
    assert!(package == run(&packages, None).0);

    let gone = &files[..1];
    assert!(run(gone, Some(&first)).0 == run(gone, None).0);
    assert_eq!(run(&[], Some(&first)).1.files, 0);
    assert!(!run(&[], None).1.is_unchanged, "there is no index yet");
}

#[test]
fn a_file_that_changes_during_a_run_is_read_again() {
    let text = "fn one() { }\nfn two() { one() }\n";
    let texts = BTreeMap::from([("main.blood", Some(text))]);
    let expected = run_with(&texts, &|_| Some(text.to_owned()), None).0;
    for after_edit in [Some(format!("\n{text}")), None] {
        let times_read = std::sync::atomic::AtomicUsize::new(0);
        let read = |_: &str| match times_read.fetch_add(1, std::sync::atomic::Ordering::SeqCst) {
            0 => Some(text.to_owned()),
            _ => after_edit.clone(),
        };
        let (during, _) = run_with(&texts, &read, None);
        assert!(during.documents.is_empty(), "the places would be wrong");
        // Restoring the original text must still trigger a reread.
        let (after, summary) = run_with(&texts, &|_| Some(text.to_owned()), Some(&during));
        assert_eq!(summary.read, 1);
        assert!(after == expected);
    }
}

#[test]
fn files_of_one_size_and_time_can_change_places() {
    let (one, two) = ("\nfn one() { }\n", "fn two() { }\n\n");
    let main = ("main.blood", Some("fn main() { one(); two() }\n"));
    let before = [("a.blood", Some(one)), ("b.blood", Some(two)), main];
    let after = [("a.blood", Some(two)), ("b.blood", Some(one)), main];
    let (first, _) = run(&before, None);
    let (next, _) = run(&after, Some(&first));
    assert!(next.documents != first.documents);
    assert!(next == run(&after, None).0);
}

#[test]
fn a_file_that_cannot_be_read_keeps_no_outdated_names() {
    let root = ("root.blood", Some("fn helper() { }\n"));
    let user = (
        "user.blood",
        Some("namespace shop\nfn main() { helper() }\n"),
    );
    let (first, _) = run(&[root, user], None);
    // The new namespace-local `helper` shadows the global function.
    let shop = ("shop.blood", Some("namespace shop\nfn helper() { }\n"));
    let files = [root, shop, ("user.blood", None)];
    assert!(run(&files, Some(&first)).0 == run(&files, None).0);
}

#[test]
fn a_file_that_cannot_be_read_could_declare_every_other_name() {
    let main = "fn main(e: image.Error) { helper() }\n";
    let main = ("main.blood", Some(main));
    let helper = ("helper.blood", Some("fn helper() { }\n"));
    let [alone, both] = [&[main][..], &[main, helper]].map(|files| run(files, None).0);
    let files = [main, ("helper.blood", None)];
    let (unread, summary) = run(&files, None);
    assert_eq!((summary.files, summary.unfinished), (2, 1));
    for name in ["helper", "Error"] {
        let is_open = |run: &Run| {
            let open = Blood.open_symbol(name);
            let mut places = run.documents["main.blood"].windows(open.len());
            places.any(|place| place == open.as_bytes())
        };
        let open = [&alone, &both, &unread].map(is_open);
        assert_eq!(open, [false, false, true], "{name}");
    }

    for earlier in [&alone, &both] {
        assert!(run(&files, Some(earlier)).0 == unread);
    }
    assert!(run(&[main], Some(&unread)).0 == alone);
    assert!(run(&[main, helper], Some(&unread)).0 == both);
}

/// Recomputes the checksum so the test exercises validation of the decoded state.
fn forged(run: &Run, change: impl FnOnce(&mut Vec<String>)) -> Run {
    let (state, _) = run.state.split_at(run.state.len() - blake3::OUT_LEN);
    let state = std::str::from_utf8(state).expect("a state is text");
    let mut lines = state.lines().map(str::to_owned).collect();
    change(&mut lines);
    let mut state = StateWriter(Vec::new());
    lines.iter().for_each(|line| state.add_declarations(line));
    Run {
        state: state.finish(),
        ..run.clone()
    }
}

#[test]
fn a_damaged_or_forged_state_does_no_harm() {
    let main = "struct Line { }\nimpl Eq for Line { fn eq(a: Line) { } }\n";
    let files = [
        ("a.blood", Some("fn a() { }\n")),
        ("main.blood", Some(main)),
    ];
    let (expected, all) = run(&files, None);
    assert_eq!(all.read, 2);
    let mut damaged = expected.clone();
    damaged.state[20] ^= 1;
    let odd = forged(&expected, |lines| drop(lines.pop()));
    let short = Run {
        state: vec![0; 7],
        ..expected.clone()
    };
    for state in [damaged, odd, short] {
        let (after, summary) = run(&files, Some(&state));
        assert_eq!(summary, all);
        assert!(after == expected);
    }

    // Bypass the unchanged fast path to exercise cached declaration validation.
    let edited = [("a.blood", Some("\nfn a() { }\n")), files[1]];
    let expected_after = run(&edited, None).0;
    for (written, wrong) in [
        // Project-local item IDs and out-of-range function spans cannot be reused.
        (r#"{"Name":["Line",[]]}"#, r#"{"Item":[999999,[]]}"#),
        (
            r#""functions":{"start":1,"end":2}"#,
            r#""functions":{"start":1,"end":9}"#,
        ),
    ] {
        let forged = forged(&expected, |lines| {
            assert!(lines[2].contains(written), "{}", lines[2]);
            lines[2] = lines[2].replace(written, wrong);
        });
        assert!(run(&edited, Some(&forged)).0 == expected_after, "{wrong}");
    }

    let large = forged(&expected, |lines| {
        lines[0] = format!("[{}]", " ".repeat(1 << 18))
    });
    assert_eq!(run(&files, Some(&large)).1, all);
}

#[test]
fn long_names_around_short_ones_do_not_fill_the_disk() {
    let namespace = format!("namespace {}\n", "n".repeat(250));
    let variants = format!("{namespace}enum E {{ {} }}\n", "A, ".repeat(5_000));
    let uses = format!("{namespace}fn f() {{ [{}] }}\n", "f, ".repeat(5_000));
    let files = [
        ("variants.blood", Some(&*variants)),
        ("uses.blood", Some(&*uses)),
        (
            "main.blood",
            Some("fn main() { helper() }\nfn helper() { }\n"),
        ),
    ];
    let (run, summary) = run(&files, None);
    assert_eq!(summary.unfinished, 2);
    // Repeating the namespace for every occurrence would dwarf the source.
    let index = run
        .documents
        .values()
        .flatten()
        .copied()
        .collect::<Vec<_>>();
    assert!(index.len() < 2_000, "{}", index.len());
    assert_eq!(
        String::from_utf8_lossy(&index).matches("helper().").count(),
        3
    );
}

#[test]
fn generic_calls_in_closures_refer_to_the_local_type_parameter() {
    let source = "enum Noise { U }
fn fill<T, U>(x: T, f: |T| -> U) -> Vec<U> {
    enqueue(|| -> () { store<U>(f(x)) })
    collect<U>()
}
";
    let (index, summary) = run(&[("main.blood", Some(source))], None);
    assert_eq!(summary.unfinished, 0);
    let bytes = &index.documents["main.blood"];
    let sites = document_sites(bytes);
    let result = (2, 12);
    assert_eq!(
        uses_of(&sites, result),
        [(2, 31), (2, 41), (3, 30), (4, 13)]
    );
    let (_, symbol, _) = sites.iter().find(|site| site.0 == result).expect("U");
    let info = read_document(bytes)
        .symbols()
        .map(|info| info.expect("a valid symbol"))
        .find(|info| info.symbol == symbol.as_str())
        .expect("the local type parameter's symbol");
    assert_eq!(info.display_name, "U");
    assert!(
        matches!(info.kind, Some(ScipKindRecord::Number(n)) if n == ScipSymbolKind::TypeParameter as i64)
    );
}

#[test]
fn type_parameters_are_inherited_once_and_shadowed_only_in_the_method() {
    let sites = sites_in(
        "struct T { value: u64 }
struct Box<T> { value: T }
enum Maybe<T> { Some(T), None }
type Pair<T> = (T, Box<T>)
trait Outer<T> { fn wrap<U>(x: T, y: U) -> Box<T> }
impl<T> Outer<T> for Box<T> {
    fn wrap<T>(x: T, y: T) -> Box<T> { Box<T> { value: x } }
    fn pick(x: T) -> T { x }
}
service Store<T> { fn pick(x: T) -> T }
fn main(x: T) -> T { x }
fn raw<r#type>(x: r#type) -> r#type { x }
fn unwrap<T>(x: Maybe<T>) -> T { let Maybe.Some<T>(v) = x else { return }; v }
",
    );
    let uses = |definition| uses_of(&sites, definition);
    assert_eq!(uses((1, 8)), [(11, 12), (11, 18)]);
    assert_eq!(uses((2, 12)), [(2, 24)]);
    assert_eq!(uses((3, 12)), [(3, 22)]);
    assert_eq!(uses((4, 11)), [(4, 17), (4, 24)]);
    assert_eq!(uses((5, 13)), [(5, 32), (5, 48)]);
    assert_eq!(uses((5, 26)), [(5, 38)]);
    assert_eq!(uses((6, 6)), [(6, 15), (6, 26), (8, 16), (8, 22)]);
    assert_eq!(uses((7, 13)), [(7, 19), (7, 25), (7, 35), (7, 44)]);
    assert_eq!(uses((10, 15)), [(10, 31), (10, 37)]);
    assert_eq!(uses((12, 8)), [(12, 19), (12, 30)]);
    assert_eq!(uses((13, 11)), [(13, 23), (13, 30), (13, 49)]);
    assert_eq!(uses((13, 52)), [(13, 76)]);
}

#[test]
fn generic_bounds_and_value_bindings_stay_separate_across_updates() {
    let main = "struct pkg.T { }
fn apply<U: Factory<T>, T>(xs: [T], t: pkg.T) -> T where T: Factory<U> {
    let x = T.make()
    let T: T = x
    let y = |v: T| -> T { v }
    let z = [take<T>(v) for v: T in xs]
    for v: T in xs { take<T>(v) }
    loop (val: T = T) { break val }
}
";
    let factory = "trait Factory<A> { fn make() -> Self }\n";
    let main = ("main.blood", Some(main));
    let files = [("factory.blood", Some(factory)), main];
    let (first, summary) = run(&files, None);
    assert_eq!(summary.unfinished, 0);
    let sites = document_sites(&first.documents["main.blood"]);
    assert_eq!(uses_of(&sites, (1, 12)), [(2, 44)]);
    assert_eq!(uses_of(&sites, (2, 10)), [(2, 69)]);
    assert_eq!(
        uses_of(&sites, (2, 25)),
        [
            (2, 21),
            (2, 33),
            (2, 50),
            (2, 58),
            (3, 13),
            (4, 12),
            (5, 17),
            (5, 23),
            (6, 19),
            (6, 32),
            (7, 12),
            (7, 27),
            (8, 16),
        ]
    );
    assert_eq!(uses_of(&sites, (4, 9)), [(8, 20)]);
    assert_eq!(uses_of(&sites, (6, 29)), [(6, 22)]);
    assert!(sites.contains(&((3, 15), "frigg blood . . Factory#make().".into(), 0)));
    let changed = factory.replace("make", "create");
    let files = [("factory.blood", Some(&*changed)), main];
    let (updated, _) = run(&files, Some(&first));
    assert_ne!(
        updated.documents["main.blood"],
        first.documents["main.blood"]
    );
    assert!(updated == run(&files, None).0);
}

#[test]
fn duplicate_and_oversized_headers_do_not_capture_or_leak_types() {
    let many = (0..65).map(|i| format!("T{i},")).collect::<String>();
    let sites = sites_in(&format!(
        "struct T {{ }}
fn bad<T, T>(x: T) -> T {{ x }}
fn wide<{many}>(x: T0) -> T0 {{ x }}
fn good(x: T) -> T {{ x }}
fn orphan(x: T) -> T where T: Show {{ x }}
"
    ));
    assert_eq!(uses_of(&sites, (1, 8)), [(4, 12), (4, 18)]);
    for column in [8, 11, 17, 23] {
        assert!(sites.contains(&((2, column), Blood.open_symbol("T"), 0)));
    }
    for column in [14, 20, 28] {
        assert!(sites.contains(&((5, column), Blood.open_symbol("T"), 0)));
    }
    assert!(
        !sites
            .iter()
            .any(|((line, _), symbol, _)| *line == 3 && symbol.starts_with("local "))
    );
}

#[test]
fn functions_share_the_type_parameters_around_them() {
    let bounds = ["Eq"; 500].join(" + ");
    let functions = (0..500).map(|number| format!("fn f{number}(a: T)\n"));
    let functions = functions.collect::<String>();
    let source = format!("trait Wide<T: {bounds}> {{\n{functions}}}\n");
    let (run, _) = run(&[("main.blood", Some(&source))], None);
    // State size must not grow as the product of member count and bound count.
    assert!(run.state.len() < 40 * source.len(), "{}", run.state.len());
}

#[test]
fn the_grammar_reads_every_declaration_of_the_standard_library() {
    let sources = standard_library_sources(STANDARD_LIBRARY);
    for line in sources.iter().flat_map(|source| source.lines()) {
        let has_error = parse(line, |_, root| root.has_error()).expect("the parser should run");
        assert!(!has_error, "{line}");
    }
}
