//! Rattle navigation across edits: distinguish program references from proof
//! names and keep calls open when the crate graph cannot establish a dependency.

use frigg_scip::check::{self, Run, Texts, run};
use frigg_scip::{Language, OPEN_PREFIX, Role};
use frigg_scip_rattle::Rattle;

fn references<'a>(index: &'a Run, path: &str, line: u32) -> Vec<&'a str> {
    let doc = &index.documents[path];
    doc.occurrences
        .iter()
        .filter(|hit| !hit.is_definition && hit.place.start_line == line)
        .map(|hit| doc.symbols[hit.symbol as usize].as_str())
        .collect()
}

#[test]
fn format_width_captures_link_only_the_identifier_after_padding_flags() {
    let source = r#"fn fill(sink: Sink) {
        for width in [8] {
            println!("{:<width$} {:*>width$} {:é^width$} {:0width$} {:+0width$}", 1, 2, 3, 4, 5);
            write!(sink, "{:>width$} {:-^width$.1} {:#0width$x}", 6, 7, 8);
        }
    }"#;
    let files = Texts::from([("fill.rt".into(), source.into())]);
    let index = run(&Rattle, &files, None);
    let hits = &index.documents["fill.rt"].occurrences;
    let width = hits
        .iter()
        .find(|hit| hit.is_definition && hit.place.start_line == 1)
        .expect("loop variable");
    let lines: Vec<_> = source.lines().collect();
    let uses = hits
        .iter()
        .filter(|hit| !hit.is_definition && hit.symbol == width.symbol)
        .map(|hit| {
            let p = hit.place;
            &lines[p.start_line as usize][p.start_column as usize..p.end_column as usize]
        })
        .collect::<Vec<_>>();
    assert_eq!(uses, ["width"; 8]);
}

#[test]
fn forwarded_format_builtins_read_the_callers_bindings_only_in_the_selected_arm() {
    let rules = r#"#[macro_export]
macro_rules! packet {
    (raw $s:literal) => { $s };
    ($s:expr $(, $v:expr)* $(,)?) => { builtin # format_args $crate::display };
}
#[macro_export]
macro_rules! write {
    ($sink:expr, $($rest:tt)+) => { $sink.emit(&$crate::packet!($($rest)+)) };
}"#;
    let source = r#"use crate::write;
macro_rules! println { ($text:expr) => { $text }; }
fn show(f: Sink, other: u8) {
    for byte in [7] {
        write!(f, "\\x{byte:02X}")?;
        write!(f, "{{byte}}");
        write!(f, "{byte}", byte = other);
        write!(f, raw "{byte}");
        println!("{byte}");
    }
}"#;
    let mut files = Texts::from([
        ("lib.rt".into(), "mod macros; mod sample;".into()),
        ("macros.rt".into(), rules.into()),
        ("sample.rt".into(), source.into()),
    ]);
    let index = run(&Rattle, &files, None);
    let uses = |run: &Run, name: &str| {
        let doc = &run.documents["sample.rt"];
        let local = doc
            .declarations
            .iter()
            .find(|d| d.name == name)
            .expect("local");
        doc.occurrences
            .iter()
            .filter(|hit| !hit.is_definition && hit.symbol == local.symbol)
            .map(|hit| {
                (
                    hit.place.start_line,
                    hit.place.start_column,
                    hit.place.end_column,
                )
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(uses(&index, "byte"), [(4, 23, 27)]);
    assert_eq!(uses(&index, "other"), [(6, 35, 40)]);

    // Changing only the inner rule must also invalidate a previously indexed caller.
    files.insert(
        "macros.rt".into(),
        rules.replace("builtin # format_args $crate::display", "$s"),
    );
    let plain = run(&Rattle, &files, Some(&index));
    assert_eq!(plain.documents, run(&Rattle, &files, None).documents);
    assert!(uses(&plain, "byte").is_empty());
}

#[test]
fn contracts_and_ghost_imports_do_not_call_program_functions() {
    assert_eq!(Rattle.role("src/tally.rt"), Some(Role::Source));
    assert_eq!(Rattle.role("src/tally.rs"), None);
    assert_eq!(Rattle.role("specs/Tally.antt"), None);
    let files = Texts::from([
        ("src/lib.rt".into(), "mod counter;\n\
            use counter::{tick as step, Counter};\n\
            ghost { from specs.Counter use tick };\n\
            pub fn run(c: &Counter)\n\
            requires { tick(c) } ensures { ∀ x, { step(x) } }\n\
            {\n\
                prove! { tick(c) };\n\
                do { step(); } finally { c.clear(); }\n\
                { let step = || (); step(); }\n\
                step();\n\
            }".into()),
        ("src/counter.rt".into(), "pub struct Counter; pub fn tick() {} impl Counter { pub fn clear(&self) ensures { True } {} }".into()),
    ]);
    let index = run(&Rattle, &files, None);
    for line in [2, 6] {
        assert!(references(&index, "src/lib.rt", line).is_empty());
    }
    let tick = "frigg rattle root . lib/counter/tick().";
    let calls = references(&index, "src/lib.rt", 7);
    assert_eq!(calls.first(), Some(&tick));
    // `c` is visible in `tick(c)` but neither proof application is a program call.
    assert!(calls[1].starts_with("local "));
    assert_eq!(references(&index, "src/lib.rt", 4), [calls[1]]);
    assert_eq!(
        calls.last(),
        Some(&"frigg rattle root . lib/counter/impl#[Counter]clear().")
    );
    assert!(
        references(&index, "src/lib.rt", 8)
            .iter()
            .any(|s| s.starts_with("local "))
    );
    assert_eq!(references(&index, "src/lib.rt", 9), [tick]);
    check::broken_code(&Rattle, &files, 60);
}

#[test]
fn contract_parameters_precede_body_shadowing() {
    let source = "fn pick_counted(pass: &mut Codegen<'_>, run: Run, untagged: Option<u32>)
    requires { run.lowest + run.count < 2 ^ 31 }
    ensures { Adds pass.old pass.new (spec.PickCounted (run_from run) (to_maybe untagged)) }
{
    let Some(untagged) = untagged else { return };
    pass.load_word(Rdx, untagged as u64);
}";
    let files = Texts::from([("lib.rt".into(), source.into())]);
    let index = run(&Rattle, &files, None);
    let doc = &index.documents["lib.rt"];
    let positions = |name: &str| {
        doc.declarations
            .iter()
            .filter(|decl| decl.name == name)
            .map(|decl| {
                doc.occurrences
                    .iter()
                    .filter(|hit| hit.symbol == decl.symbol)
                    .map(|hit| (hit.place.start_line + 1, hit.place.start_column + 1))
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        positions("untagged"),
        [vec![(1, 51), (3, 81), (5, 26)], vec![(5, 14), (6, 25)]]
    );
    assert_eq!(positions("run"), [vec![(1, 41), (2, 16), (2, 29), (3, 66)]]);
    assert_eq!(positions("pass"), [vec![(1, 17), (3, 20), (3, 29), (6, 5)]]);
    assert_eq!(references(&index, "lib.rt", 2).len(), 4);
}

#[test]
fn conditional_contracts_read_arguments_without_borrowing_proof_names() {
    let source = "struct Buffer;
impl Buffer {
    async fn take(&mut self, index: usize, io: usize)
        panics_only_if { length self.old ≤ index }
        total_if { index < 10 }
        canceled { self.new ≡ self.old }
        always io { length io.log ≤ index }
    { (self, index, io); }
}";
    let files = Texts::from([("lib.rt".into(), source.into())]);
    let index = run(&Rattle, &files, None);
    let body = references(&index, "lib.rt", 7);
    assert_eq!(body.len(), 3);
    assert_eq!(references(&index, "lib.rt", 3), body[..2]);
    assert_eq!(references(&index, "lib.rt", 4), [body[1]]);
    assert_eq!(references(&index, "lib.rt", 5), [body[0], body[0]]);
    assert_eq!(references(&index, "lib.rt", 6), [body[1]]);
}

#[test]
fn clause_labels_projections_binders_and_comments_are_not_parameter_reads() {
    let source = r#"fn keep(x: u8, y: u8)
    requires x { specs.x x.x x-model x' x? x+y-- x y
                 {- x {- y -} -} "x y" }
    ensures { All (λ x. x + y) x × (∀ x, { x }) }
    ensures { result ≡ specs.larger x y }
    spec { λ x. x y }
    ensures { record { x = y; y = x } }
    ensures { All (λ «x». x + y) «x» }
{ (x, y); }"#;
    let files = Texts::from([("lib.rt".into(), source.into())]);
    let index = run(&Rattle, &files, None);
    let body = references(&index, "lib.rt", 8);
    assert_eq!(body.len(), 2);
    assert_eq!(references(&index, "lib.rt", 1), [body[0]]);
    assert!(references(&index, "lib.rt", 2).is_empty());
    assert_eq!(references(&index, "lib.rt", 3), [body[1], body[0]]);
    assert_eq!(references(&index, "lib.rt", 4), body);
    assert!(references(&index, "lib.rt", 5).is_empty());
    for line in [6, 7] {
        assert_eq!(references(&index, "lib.rt", line), [body[1], body[0]]);
    }
}

#[test]
fn dependent_products_read_outer_arguments_but_not_proof_names_or_fields() {
    let source = "fn gives() {}
fn edit(extension: u8, now: u8, text: u8)
    ensures edits { (text : List ℕ) × gives(extension) text × specs.now text }
    panics_only_if {
        ((text : List ℕ) × S-AsOsStr.gives extension text × ¬ (Lacks 47 text))
        ⊎ allows (record { now = extension }) panic
        ⊎ drops extension text
    }
{ (extension, now, text); }";
    let files = Texts::from([("lib.rt".into(), source.into())]);
    let index = run(&Rattle, &files, None);
    let body = references(&index, "lib.rt", 8);
    assert_eq!(body.len(), 3);
    for line in [2, 4, 5] {
        assert_eq!(references(&index, "lib.rt", line), [body[0]]);
    }
    assert_eq!(references(&index, "lib.rt", 6), [body[0], body[2]]);
    // No partial-coverage marker on the parameters.
    assert!(
        references(&index, "lib.rt", 1)
            .iter()
            .all(|s| !s.starts_with(OPEN_PREFIX))
    );
}

#[test]
fn product_binders_shadow_only_later_components_of_the_same_sequence() {
    let source = "fn check(x: u8, y: u8)
    ensures { (x : Sized x) × (y : Sized x) × Holds x y → Check x y }
    requires { (λ y. («x» : ℕ) × P x y → Q x y) y }
    requires { (x : ℕ) → P x y }
    requires { (i : ℕ) × let z = x in P z y }
    requires { (i : ) × P x y }
    requires { P x y × (i : ℕ) × }
    requires { (i : ℕ) × P x ⊎ Q y }
    requires { record { field : Pair x y } }
    requires { P (i : ℕ) × Q x y }
{ (x, y); }";
    let files = Texts::from([("lib.rt".into(), source.into())]);
    let index = run(&Rattle, &files, None);
    let body = references(&index, "lib.rt", 10);
    assert_eq!(body.len(), 2);
    assert_eq!(references(&index, "lib.rt", 1), [body[0], body[0], body[1]]);
    assert_eq!(references(&index, "lib.rt", 2), body);
    for line in 3..=9 {
        assert_eq!(
            references(&index, "lib.rt", line),
            ["frigg open rattle . x.", "frigg open rattle . y."]
        );
    }
}

#[test]
fn possible_contract_reads_stay_open_without_proof_scope_or_a_unique_parameter() {
    let source = "fn pick(x: u8, y: u8)
    requires { let value = x in value < y }
    ensures { elim result [ Some value ↦ y ≡ value | None ↦ x ≡ 0 ] }
{ x + y; }
fn duplicate(x: u8, x: u8)
    requires { x < 9 }
    ensures { All (λ n. x < n) result }
{}
fn ghost_collision(x: u8) ghost x: { ℕ }
    requires { x < 9 }
{}";
    let files = Texts::from([("lib.rt".into(), source.into())]);
    let index = run(&Rattle, &files, None);
    let (x, y) = ("frigg open rattle . x.", "frigg open rattle . y.");
    assert_eq!(references(&index, "lib.rt", 1), [x, y]);
    assert_eq!(references(&index, "lib.rt", 2), [y, x]);
    for line in [5, 6, 9] {
        assert_eq!(references(&index, "lib.rt", line), [x]);
    }
}

#[test]
fn receivers_and_closure_arguments_have_their_own_contract_scope() {
    let source = "struct S;
impl S {
    fn pick(&self, x: u8)
        requires* { IsReady self.now x }
    {
        let next = |x: u8|
            ensures { result ≡ x }
        { x };
        (self, x);
    }
}";
    let files = Texts::from([("lib.rt".into(), source.into())]);
    let index = run(&Rattle, &files, None);
    let outer = references(&index, "lib.rt", 8);
    let inner = references(&index, "lib.rt", 7);
    assert_eq!(outer.len(), 2);
    assert_eq!(inner.len(), 1);
    assert_ne!(outer[1], inner[0]);
    assert_eq!(references(&index, "lib.rt", 3), outer);
    assert_eq!(references(&index, "lib.rt", 6), inner);
}

#[test]
fn a_named_trait_proves_the_method_even_when_try_loses_the_receiver_type() {
    let caller = "mod dial;
use dial::{Step as Shift, Dial};
fn update(mut known: Dial) {
    let mut other = dial::load()?;
    Shift::tick(&mut other);
    Shift::tick(&mut known);
    other.tick();
    Shift::reset(&mut other);
    Missing::tick(&mut other);
}";
    let api = "pub struct Dial;
pub struct Result<T>(T);
pub fn load() -> Result<Dial> { Result(Dial) }
pub trait Step<level l> logic l { fn tick(&mut self) requires { True }; }
impl Step for Dial { fn tick(&mut self) {} }
pub trait Other { fn reset(&mut self); }";
    let mut files = Texts::from([
        ("lib.rt".into(), caller.into()),
        ("dial.rt".into(), api.into()),
    ]);
    let index = run(&Rattle, &files, None);
    let step = "frigg rattle root . lib/dial/Step#";
    let tick = "frigg rattle root . lib/dial/Step#tick().";
    let open = "frigg open rattle . tick.";
    assert_eq!(references(&index, "lib.rt", 4)[..2], [step, tick]);
    assert_eq!(
        references(&index, "lib.rt", 5)[1],
        "frigg rattle root . lib/dial/impl#[`Step for Dial`]tick()."
    );
    assert_eq!(references(&index, "lib.rt", 6)[1], open);
    assert_eq!(
        references(&index, "lib.rt", 7)[1],
        "frigg open rattle . reset."
    );
    assert_eq!(references(&index, "lib.rt", 8)[1], open);

    files.insert(
        "dial.rt".into(),
        api.replace("requires { True };", "; fn tick(&mut self);"),
    );
    let duplicate = run(&Rattle, &files, Some(&index));
    assert_eq!(references(&duplicate, "lib.rt", 4)[..2], [step, open]);
    assert_eq!(duplicate.documents, run(&Rattle, &files, None).documents);
}

#[test]
fn known_traits_keep_their_impls_when_receiver_imports_are_missing() {
    let files = Texts::from([(
        "src/lib.rt".into(),
        "trait Write { fn flush(&self); }\n\
         impl<W: Write> Write for Missing<W> { fn flush(&self) {} }\n\
         impl<W: Write> fmt::Write for Text<W> {}\n\
         struct Other;\n\
         fn check(x: Other) { x.flush(); }"
            .into(),
    )]);
    let index = run(&Rattle, &files, None);
    let doc = &index.documents["src/lib.rt"];
    let links = doc.declarations.iter().flat_map(|item| {
        item.implements
            .iter()
            .map(|&target| (item.name.as_str(), doc.symbols[target as usize].as_str()))
    });
    assert_eq!(
        links.collect::<Vec<_>>(),
        [
            (
                "impl Write for Missing<W>",
                "frigg rattle root . lib/Write#"
            ),
            ("flush", "frigg rattle root . lib/Write#flush()."),
        ]
    );
    assert!(
        references(&index, "src/lib.rt", 4)
            .last()
            .is_some_and(|s| s.starts_with(OPEN_PREFIX))
    );
}

#[test]
fn runaway_item_macros_do_not_erase_links_in_other_files() {
    let files = Texts::from([
        ("src/lib.rt".into(), "mod math;\nfn run() { math::add(); }".into()),
        ("src/math.rt".into(), "pub fn add() {}".into()),
        ("stress.rt".into(), "macro_rules! branch { () => { mod x { branch!(); } mod y { branch!(); } }; }\nbranch!();".into()),
    ]);
    let index = run(&Rattle, &files, None);
    assert_eq!(
        references(&index, "src/lib.rt", 1).last(),
        Some(&"frigg rattle root . lib/math/add().")
    );
}

#[test]
fn competing_modules_and_globs_do_not_choose_a_winner() {
    let mut files = Texts::from([
        (
            "lib.rt".into(),
            "mod a; mod b; use a::*; use b::*;\nfn run() { save(); }".into(),
        ),
        ("a.rt".into(), "pub fn save() {}".into()),
        ("b/mod.rt".into(), "pub fn save() {}".into()),
    ]);
    let both = run(&Rattle, &files, None);
    assert!(references(&both, "lib.rt", 1)[0].starts_with(OPEN_PREFIX));
    files.insert("b/mod.rt".into(), "pub fn load() {}".into());
    let one = run(&Rattle, &files, Some(&both));
    assert_eq!(
        references(&one, "lib.rt", 1),
        ["frigg rattle root . lib/a/save()."]
    );
    assert_eq!(one.documents, run(&Rattle, &files, None).documents);
    files.insert("a/mod.rt".into(), "pub fn save() {}".into());
    let duplicate = run(&Rattle, &files, Some(&one));
    assert!(references(&duplicate, "lib.rt", 1)[0].starts_with(OPEN_PREFIX));
    assert_eq!(duplicate.documents, run(&Rattle, &files, None).documents);
}

#[test]
fn only_explicit_local_bazel_edges_connect_crates() {
    let path = "nested/cli/src/main.rt";
    let build = "nested/cli/BUILD.bazel";
    let mut files = Texts::from([
        ("nested/MODULE.bazel".into(), "module(name = 'demo')".into()),
        (
            "nested/math/BUILD.bazel".into(),
            "rattle_library(name = 'sum', root = 'values.rt')".into(),
        ),
        ("nested/math/values.rt".into(), "pub fn add() {}".into()),
        (
            build.into(),
            "rattle_binary(name = 'cli', deps = ['//math:sum'])".into(),
        ),
        (path.into(), "use sum::add;\nfn main() { add(); }".into()),
    ]);
    let linked = run(&Rattle, &files, None);
    assert_eq!(
        references(&linked, path, 1),
        ["frigg rattle sum . lib/add()."]
    );
    files.insert(
        build.into(),
        "# deps = ['//math:sum']\nrattle_binary(name = 'cli', deps = dynamic())".into(),
    );
    let separate = run(&Rattle, &files, Some(&linked));
    assert!(references(&separate, path, 1)[0].starts_with(OPEN_PREFIX));
    assert_eq!(separate.documents, run(&Rattle, &files, None).documents);
}

#[test]
fn local_rattle_rules_supply_core_for_qualified_calls_through_reexports() {
    let build = "nested/alloc/BUILD.bazel";
    let caller = "nested/alloc/src/vec/drain.rt";
    let slice = "nested/library/core/src/slice.rt";
    let rules = "//bazel:rules.bzl";
    let library = |from: &str, name: &str, options: &str| {
        format!("load('{from}', 'rattle_library')\nrattle_library(name = '{name}', {options})")
    };
    let source = "use core::slice;\nfn cut(range: u8) {\nlet range = slice::range(range);\n}";
    let mut files = Texts::from([
        ("nested/MODULE.bazel".into(), "module(name = 'demo')".into()),
        (
            "nested/library/core/BUILD.bazel".into(),
            library(rules, "core", "uses_core = False"),
        ),
        (
            "nested/library/core/src/lib.rt".into(),
            "pub mod slice;".into(),
        ),
        (slice.into(), "mod parts; pub use parts::{range};".into()),
        (
            frigg_scip_rattle::source_link("nested/library/core/src/slice/parts.rt"),
            "shared/parts.rt".into(),
        ),
        (
            "shared/parts.rt".into(),
            "pub fn range(n: u8) -> u8 { n }".into(),
        ),
        (build.into(), library(rules, "alloc", "")),
        ("nested/alloc/src/lib.rt".into(), "mod vec;".into()),
        (
            frigg_scip_rattle::source_link("nested/alloc/src/vec.rt"),
            "shared/vec.rt".into(),
        ),
        ("shared/vec.rt".into(), "mod drain;".into()),
        (caller.into(), source.into()),
        ("nested/alloc/src/loose.rt".into(), source.into()),
    ]);
    let linked = run(&Rattle, &files, None);
    let range = "frigg rattle core . lib/slice/parts/range().";
    assert_eq!(references(&linked, slice, 0).last(), Some(&range));
    let calls = references(&linked, caller, 2);
    assert_eq!(calls[..2], ["frigg rattle core . lib/slice/", range]);
    assert!(calls[2].starts_with("local "));
    let open = "frigg open rattle . range.";
    assert_eq!(references(&linked, "nested/alloc/src/loose.rt", 2)[1], open);

    for (from, options, expected) in [
        (rules, "uses_core = True", range),
        (rules, "uses_core = False", open),
        (rules, "uses_core = False, deps = ['//library/core']", range),
        (rules, "uses_core = flag()", open),
        (rules, "deps = ['//other:core']", open),
        (rules, "deps = computed()", open),
        ("@rattle//bazel:rules.bzl", "", open),
    ] {
        files.insert(build.into(), library(from, "alloc", options));
        let edited = run(&Rattle, &files, Some(&linked));
        assert_eq!(
            references(&edited, caller, 2)[1],
            expected,
            "{from} {options}"
        );
        assert_eq!(edited.documents, run(&Rattle, &files, None).documents);
    }

    files.insert(build.into(), library(rules, "alloc", ""));
    files.insert(
        slice.into(),
        "mod parts; mod other { pub fn range() {} } pub use parts::range; pub use other::range;"
            .into(),
    );
    let ambiguous = run(&Rattle, &files, Some(&linked));
    assert_eq!(references(&ambiguous, caller, 2)[..2], [calls[0], open]);
    assert_eq!(ambiguous.documents, run(&Rattle, &files, None).documents);
}

#[test]
fn a_linked_module_finds_only_its_declared_children_beside_the_link() {
    let build = "resolve/BUILD.bazel";
    let module = "resolve/src/collect.rt";
    let source = "shared/collector.rt";
    let child = "resolve/src/collect/blocks.rt";
    let loose = "resolve/src/collect/loose.rt";
    let calls = "use syntax::Body;\nfn read(b: &Body) { b.items(); }";
    let mut files = Texts::from([
        (
            "syntax/BUILD.bazel".into(),
            "rattle_library(name = 'syntax')".into(),
        ),
        (
            "syntax/src/lib.rt".into(),
            "pub struct Body; impl Body { pub fn items(&self) {} }".into(),
        ),
        (
            build.into(),
            "rattle_library(name = 'resolve', deps = ['//syntax'])".into(),
        ),
        ("resolve/src/lib.rt".into(), "mod collect;".into()),
        (source.into(), "pub(crate) mod blocks;".into()),
        (child.into(), calls.into()),
        (loose.into(), calls.into()),
    ]);
    let open = "frigg open rattle . items.";
    let missing = run(&Rattle, &files, None);
    assert_eq!(references(&missing, child, 1).last(), Some(&open));

    let link = frigg_scip_rattle::source_link(module);
    files.insert(link.clone(), source.into());
    let linked = run(&Rattle, &files, Some(&missing));
    assert_eq!(
        references(&linked, child, 1).last(),
        Some(&"frigg rattle syntax . lib/impl#[Body]items().")
    );
    assert_eq!(references(&linked, loose, 1).last(), Some(&open));
    assert!(linked.documents.contains_key(source) && !linked.documents.contains_key(module));
    assert_eq!(linked.documents, run(&Rattle, &files, None).documents);

    files.remove(&link);
    let unlinked = run(&Rattle, &files, Some(&linked));
    assert_eq!(unlinked.documents, missing.documents);

    files.insert(link, source.into());
    files.insert(
        build.into(),
        "rattle_library(name = 'resolve', deps = dynamic())".into(),
    );
    let computed = run(&Rattle, &files, Some(&linked));
    assert_eq!(references(&computed, child, 1).last(), Some(&open));
    assert_eq!(computed.documents, run(&Rattle, &files, None).documents);
}

#[test]
fn only_a_proven_build_edge_can_select_the_local_std() {
    let build = "tests/BUILD.bazel";
    let path = "tests/editing.rt";
    let program = "#![dialect(Rust)]\n\
                   use std::collections::binary_heap::PeekMut;\n\
                   fn main() { println!(\"{}\",\n\
                       PeekMut::pop()); }";
    let heap = "pub struct PeekMut; impl PeekMut { pub fn pop() {} }";
    let mut files = Texts::from([
        (
            "library/std/BUILD.bazel".into(),
            "rattle_library(name = 'std')".into(),
        ),
        (
            "library/std/src/lib.rt".into(),
            format!("pub mod collections {{ pub mod binary_heap {{ {heap} }} }}"),
        ),
        ("dialect/binary_heap.rt".into(), heap.into()),
        (
            build.into(),
            "[program_test(name = name, root = name + '.rt', deps = ['//library/std'])\n\
              for name in ['editing', 'heap_batches']]"
                .into(),
        ),
        (path.into(), program.into()),
        ("tests/heap_batches.rt".into(), program.into()),
    ]);
    let loose = run(&Rattle, &files, None);
    let open = ["frigg open rattle . PeekMut.", "frigg open rattle . pop."];
    assert_eq!(references(&loose, path, 3), open);

    files.insert(
        build.into(),
        "rattle_binary(name = 'editing', root = 'editing.rt', deps = ['//library/std'])".into(),
    );
    let linked = run(&Rattle, &files, Some(&loose));
    assert_eq!(
        references(&linked, path, 3),
        [
            "frigg rattle std . lib/collections/binary_heap/PeekMut#",
            "frigg rattle std . lib/collections/binary_heap/impl#[PeekMut]pop().",
        ]
    );
    // Another file in the same directory is not part of that binary.
    assert_eq!(references(&linked, "tests/heap_batches.rt", 3), open);
    assert_eq!(linked.documents, run(&Rattle, &files, None).documents);
}

#[test]
fn unproven_crates_and_their_members_stay_open() {
    let files = Texts::from([(
        "lib.rt".into(),
        "extern crate core;\n\
         fn run() { core::a(); alloc::b(); std::c(); proc_macro::d(); test::e(); }"
            .into(),
    )]);
    let index = run(&Rattle, &files, None);
    assert_eq!(
        references(&index, "lib.rt", 0),
        ["frigg open rattle . core."]
    );
    let calls = references(&index, "lib.rt", 1);
    assert_eq!(calls.len(), 10);
    assert!(
        calls.iter().all(|s| s.starts_with(OPEN_PREFIX)),
        "{calls:?}"
    );
}
