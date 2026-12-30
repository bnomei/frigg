//! Incremental invalidation, state validation and bounded resolution on Blood sources.

use std::collections::BTreeMap;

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

fn document_sites(bytes: &[u8]) -> Vec<Site> {
    use frigg_scip_codec::reader::{ScipDocumentReader, ScipIndexReader};

    let (_, parts) = ScipIndexReader::new(io::Cursor::new(bytes), bytes.len())
        .find_documents(1)
        .expect("a valid SCIP index");
    let document = ScipDocumentReader::new(&bytes[parts[0].clone()], parts[0].start);
    document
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

/// These fixtures declare their fields on line one and locals below it.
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
