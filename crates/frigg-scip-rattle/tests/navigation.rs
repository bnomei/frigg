//! Exercise public incremental documents, including inputs that must not link.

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
    for line in [2, 4, 6] {
        assert!(references(&index, "src/lib.rt", line).is_empty());
    }
    let tick = "frigg rattle root . lib/counter/tick().";
    let calls = references(&index, "src/lib.rt", 7);
    assert_eq!(calls.first(), Some(&tick));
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
