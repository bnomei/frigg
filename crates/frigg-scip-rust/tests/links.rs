//! Rust navigation cases distinguishing exact, open, outside and absent references.

use frigg_scip::check::{Texts, run};
use frigg_scip_rust::Rust;

const MANIFEST: (&str, &str) = (
    "Cargo.toml",
    "[package]\nname = \"demo\"\nedition = \"2021\"\n[dependencies]\noutside = \"1\"\n",
);

/// Short targets of `<<marked>>` references in input order.
fn links(files: &[(&str, &str)]) -> Vec<String> {
    let short = |symbol: String| match symbol.strip_prefix("frigg rust demo . ") {
        Some(symbol) => symbol.to_owned(),
        None => symbol
            .split(['/', ' '])
            .find(|part| ["open", "outside", "nothing"].contains(part))
            .expect("other symbols say what they stand for")
            .to_owned(),
    };
    symbols(files).into_iter().map(short).collect()
}

fn symbols(files: &[(&str, &str)]) -> Vec<String> {
    let mut wanted = Vec::new();
    let mut texts = Texts::from([(MANIFEST.0.to_owned(), MANIFEST.1.to_owned())]);
    for (path, marked) in files {
        let mut text = String::new();
        for (index, part) in marked.split("<<").enumerate() {
            let (name, rest) = if index == 0 {
                ("", part)
            } else {
                part.split_once(">>").expect("`<<` needs `>>`")
            };
            if index > 0 {
                let line = text.matches('\n').count() as u32;
                let column = text.len() - text.rfind('\n').map_or(0, |at| at + 1);
                wanted.push(((*path).to_owned(), line, column as u32));
            }
            text.push_str(name);
            text.push_str(rest);
        }
        texts.insert((*path).to_owned(), text);
    }
    let documents = run(&Rust, &texts, None).documents;
    let target = |(path, line, column): &(String, u32, u32)| {
        let document = &documents[path];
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
        document.symbols[occurrence.symbol as usize].clone()
    };
    wanted.iter().map(target).collect()
}

#[test]
fn names_follow_imports_types_and_signatures() {
    let found = links(&[
        (
            "src/lib.rs",
            "mod shapes;\n\
             pub use shapes::{Circle as Round, traits::*};\n\
             macro_rules! make { ($name:ident) => { $name::new() }; }\n\
             fn run(all: Vec< <<Round>> >) {\n\
                 let one = make!(<<Round>>);\n\
                 one.<<grow>>().<<area>>();\n\
                 all.iter().map(|each| each.<<size>>);\n\
             }\n\
             fn any<T: <<Area>>>(one: T) { one.<<area>>(); one.<<missing>>(); }\n",
        ),
        (
            "src/shapes.rs",
            "pub struct Circle { pub size: u32 }\n\
             impl Circle { pub fn new() -> Self { todo!() } pub fn grow(&self) -> Circle { todo!() } }\n\
             impl traits::Area for Circle { fn area(&self) {} }\n\
             pub mod traits { pub trait Area { fn area(&self); } }\n",
        ),
    ]);
    let expected = [
        "lib/shapes/Circle#",
        "lib/shapes/Circle#",
        "lib/shapes/impl#[Circle]grow().",
        "lib/shapes/impl#[`Area for Circle`]area().",
        "lib/shapes/Circle#size.",
        "lib/shapes/traits/Area#",
        "lib/shapes/traits/Area#area().",
        "outside",
    ];
    assert_eq!(found, expected);
}

#[test]
fn a_module_does_not_hide_the_primitive_type_with_its_name() {
    let source = "mod bool { pub fn run() {} }\nfn yes(one: <<bool>>) { <<bool>>::<<run>>(); }\n";
    assert_eq!(
        links(&[("src/lib.rs", source)]),
        ["outside", "lib/bool/", "lib/bool/run()."]
    );
}

#[test]
fn code_sees_the_declarations_of_its_own_configuration() {
    let found = links(&[(
        "src/lib.rs",
        "#[cfg(not(other))] mod imp { pub struct Handle; impl Handle { pub fn close(&self) {} } }\n\
         #[cfg(other)] mod imp { pub struct Handle; impl Handle { pub fn close(&self) {} } }\n\
         pub struct Owner { inner: imp::Handle }\n\
         fn kept(owner: Owner, one: imp::<<Handle>>) { one.<<close>>(); owner.inner.<<close>>(); }\n\
         #[cfg(other)] fn removed(owner: Owner, one: imp::<<Handle>>) { one.<<close>>(); owner.<<inner>>.<<close>>(); }\n\
         fn both(owner: Owner) { #[cfg(other)] { owner.<<inner>>.<<close>>(); } }\n",
    )]);
    let kept = [
        "lib/imp/Handle#",
        "lib/imp/impl#[Handle]close().",
        "lib/imp/impl#[Handle]close().",
    ];
    let removed = ["open", "open", "lib/Owner#inner.", "open"];
    let both = ["lib/Owner#inner.", "open"];
    assert_eq!(found, [&kept[..], &removed, &both].concat());
}

#[test]
fn what_cfg_removes_hides_nothing_that_is_kept() {
    let found = links(&[(
        "src/lib.rs",
        "mod a { pub struct Shape; pub struct Pair(u8, u8); }\n\
         mod b { pub struct Shape; }\n\
         use a::*;\n\
         #[cfg(other)] use b::Shape;\n\
         #[cfg(other)] use a::Pair as Guard;\n\
         #[cfg(not(other))] use std::sync::Condvar as Guard;\n\
         fn run(one: <<Shape>>, two: <<Guard>>) {}\n",
    )]);
    // `Pair` introduces a tuple constructor in the value namespace; `Condvar` does not.
    assert_eq!(found, ["lib/a/Shape#", "outside"]);
}

#[test]
fn an_import_from_outside_shares_its_name_with_a_declaration() {
    let source = "use outside::Error;\n\
                  #[derive(Error)] pub enum Error { Io }\n\
                  fn run() -> Result<(), <<Error>>> { Err(<<Error>>::<<Io>>) }\n";
    let own = ["lib/Error#", "lib/Error#", "lib/Error#Io#"];
    assert_eq!(links(&[("src/lib.rs", source)]), own);
    // A build script can select either binding.
    let source = "#[cfg(fast)] use outside::Error;\n\
                  #[cfg(not(fast))] pub struct Error;\n\
                  fn run(one: <<Error>>) {}\n";
    let script = ("build.rs", "fn main() {}\n");
    assert_eq!(links(&[("src/lib.rs", source), script]), ["open"]);
}

#[test]
fn a_flag_that_a_build_script_can_set_leaves_both_choices() {
    let source = "#[cfg(fast)] mod imp { pub fn run() {} }\n\
                  #[cfg(not(fast))] mod imp { pub fn run() {} }\n\
                  fn main() { imp::<<run>>(); }\n";
    assert_eq!(links(&[("src/lib.rs", source)]), ["lib/`imp[1]`/run()."]);
    let script = ("build.rs", "fn main() {}\n");
    assert_eq!(links(&[("src/lib.rs", source), script]), ["open"]);
}

#[test]
fn a_trait_from_outside_can_have_more_impls_than_the_project_shows() {
    let found = links(&[(
        "src/lib.rs",
        "use outside::Stream;\n\
         struct Numbers;\n\
         impl Stream for Numbers { fn size_hint(&self) {} fn poll(&mut self) {} }\n\
         fn run(mut own: Numbers, lent: &mut Numbers, boxed: Box<Numbers>) {\n\
             own.<<size_hint>>(); own.<<poll>>();\n\
             lent.<<poll>>(); lent.<<size_hint>>(); boxed.<<size_hint>>();\n\
         }\n",
    )]);
    let own = [
        "lib/impl#[`Stream for Numbers`]size_hint().",
        "lib/impl#[`Stream for Numbers`]poll().",
    ];
    // Stream impls for `&mut S` and `Box<S>` can take precedence over the inner `size_hint`.
    let lent = ["lib/impl#[`Stream for Numbers`]poll().", "open", "open"];
    assert_eq!(found, [&own[..], &lent].concat());
}

const SHAPES: &str = "pub struct A; impl A { pub fn m(&self) {} }\n\
                      pub struct B; impl B { pub fn m(&self) {} }\n";
const A_M: &str = "lib/impl#[A]m().";
const B_M: &str = "lib/impl#[B]m().";

/// `A` and `B` both define `m`, so the target distinguishes inferred receiver types.
fn links_of(source: &str) -> Vec<String> {
    links(&[("src/lib.rs", &format!("{SHAPES}{source}"))])
}

#[test]
fn only_explicit_trait_paths_can_fall_back_to_a_project_declaration() {
    let found = links_of(
        "trait Tune<T> { fn tune(&self, t: T); }
         impl Tune<A> for B { fn tune(&self, t: A) {} }
         impl Tune<B> for B { fn tune(&self, t: B) {} }
         trait Preset: Tune<A> { const LEVEL: u8; }
         trait Check { fn check(&self); }
         impl<T: outside::Marker> Check for T { fn check(&self) {} }
         impl From<A> for B { fn from(_: A) -> Self { B } }
         fn run(b: B) {
             Tune::<<tune>>(&b, unknown());
             <B as Tune<_>>::<<tune>>(&b, unknown());
             B::<<tune>>(&b, unknown());
             b.<<tune>>(unknown());
             Preset::<<tune>>(&b, unknown());
             let _ = Preset::<<LEVEL>>;
             Tune::<<tune>>(&b, A);
             Check::<<check>>(&b);
             From::<<from>>(A);
         }",
    );
    assert_eq!(
        found,
        [
            "lib/Tune#tune().",
            "lib/Tune#tune().",
            "open",
            "open",
            "open",
            "open",
            "lib/impl#[`Tune<A> for B`]tune().",
            "lib/Check#check().",
            "open",
        ]
    );
}

#[test]
fn items_in_a_block_hide_variables_and_type_parameters_around_it() {
    let found = links_of(
        "fn one(x: A) { { static x: B = B; x.<<m>>(); } x.<<m>>(); }\n\
         mod deep { pub fn x() -> super::B { super::B } }\n\
         fn two(x: A) { { use deep::*; <<x>>().<<m>>(); let x = A; x.<<m>>(); } }\n\
         fn three<T>(t: T) { struct T; impl T { fn own(&self) {} } T.<<own>>(); }\n",
    );
    let own = "lib/three()./impl#[T]own().";
    let own = own.replace("three()./", "three().");
    let expected = [B_M, A_M, "lib/deep/x().", B_M, A_M, &own];
    assert_eq!(found, expected);
}

#[test]
fn a_macro_counts_from_its_declaration_on() {
    let found = links(&[
        (
            "src/lib.rs",
            "mod early;\n\
             macro_rules! make { () => { 1 }; }\n\
             mod late;\n\
             fn run() { <<make>>!(); macro_rules! make { () => { 2 }; } <<make>>!(); }\n\
             #[macro_use] mod macros;\n\
             fn used() { <<other>>!(); }\n\
             pub(crate) use other as renamed;\n",
        ),
        (
            "src/early.rs",
            "fn run() { <<make>>!(); crate::<<renamed>>!(); }\n",
        ),
        ("src/late.rs", "fn run() { <<make>>!(); }\n"),
        ("src/macros.rs", "macro_rules! other { () => {}; }\n"),
    ]);
    let make = "lib/make!";
    let other = "lib/macros/other!";
    let root = [make, "lib/run().make!", other];
    let (early, late) = (["open", other], [make]);
    assert_eq!(found, [&root[..], &early, &late].concat());
}

#[test]
fn writes_link_the_bang_without_taking_the_macro_or_its_arguments() {
    let found = symbols(&[(
        "src/lib.rs",
        r#"
        enum Output<'a> { Fmt(&'a mut dyn std::fmt::Write) }
        impl Output<'_> {
            fn write_fmt(&mut self, _: std::fmt::Arguments<'_>) -> std::fmt::Result { Ok(()) }
        }
        fn print(handle: &mut Output, line: &str) -> std::fmt::Result {
            <<handle>>.<<write_fmt>>(format_args!("{}", <<line>>))?;
            <<write>><<!>>(<<handle>>, "{<<line>>}")?;
            match handle {
                Output::Fmt(handle) => write<<!>>(<<handle>>, "{}", line)?,
            }
            <<writeln>> /* newline */ <<!>>[<<handle>>]
        }
        "#,
    )]);
    let method = "frigg rust demo . lib/impl#[Output]write_fmt().";
    let (handle, line, inner) = (&found[0], &found[2], &found[8]);
    assert_eq!(found[1], method);
    assert!(handle.starts_with("local ") && line.starts_with("local "));
    assert!(inner.starts_with("local ") && inner != handle);
    let write = ["frigg outside rust . write.", method, handle, line];
    let writeln = ["frigg outside rust . writeln.", method, handle];
    assert_eq!(found[3..7], write);
    assert_eq!(found[7], "nothing");
    assert_eq!(found[9..], writeln);
}

#[test]
fn writes_need_one_project_method_on_the_destination() {
    let found = links(&[(
        "src/lib.rs",
        r#"
        struct A; struct B;
        impl A { fn write_fmt(&mut self, _: std::fmt::Arguments) {} }
        impl B { fn write_fmt(&mut self, _: std::fmt::Arguments) {} }
        struct Both;
        trait First { fn write_fmt(&mut self, _: std::fmt::Arguments) {} }
        trait Second { fn write_fmt(&mut self, _: std::fmt::Arguments) {} }
        impl First for Both {}
        impl Second for Both {}
        fn print(mut a: A, b: &mut B, mut both: Both, s: &mut String, x: outside::Writer) {
            std::write<<!>>(&mut a, "{:?}", b);
            ::core::writeln<<!>>{b, "ok"};
            write<<!>>(both, "ambiguous");
            writeln<<!>>(s, "{:?}", a);
            write<<!>>(x, "outside");
            writeln<<!>>(unknown());
        }
        "#,
    )]);
    assert_eq!(
        found,
        [
            "lib/impl#[A]write_fmt().",
            "lib/impl#[B]write_fmt().",
            "nothing",
            "nothing",
            "nothing",
            "nothing",
        ]
    );
}

#[test]
fn a_custom_write_macro_does_not_imply_a_method_call() {
    let found = links_of(
        r#"
        impl A { fn write_fmt(&mut self, _: std::fmt::Arguments) {} }
        macro_rules! write { ($x:expr, $s:literal) => { $x.m() }; }
        fn print(a: &mut A) {
            <<write>><<!>>(a, "local");
            outside::write<<!>>(a, "qualified");
            { use outside::writeln; writeln<<!>>(a); }
            { use outside::*; writeln<<!>>(a); }
            { use outside as std; std::write<<!>>(a, "shadowed"); }
        }
        "#,
    );
    assert_eq!(found[0], "lib/write!");
    assert_eq!(found[1..], ["nothing"; 5]);
}

#[test]
fn a_macro_item_is_found_by_its_path() {
    let found = links_of(
        "fn early() { <<pick>>!(A); inner::<<make>>!(B); }\n\
         pub macro pick { ($e:expr) => { $e }, () => {} }\n\
         mod inner {\n\
             pub(crate) macro make($name:ident) { struct $name; }\n\
             fn run() { <<pick>>!(1); super::<<pick>>!(2); <<make>>!(C); }\n\
         }\n",
    );
    let (pick, make) = ("lib/pick!", "lib/inner/make!");
    assert_eq!(found, [pick, make, "open", pick, make]);
}

#[test]
fn a_macro_in_a_function_sees_the_variables_before_it() {
    let found = links_of(
        "fn one() -> B { B }\n\
         macro_rules! outer { () => { one }; }\n\
         fn run() { let one = A; macro_rules! inner { () => { one }; } inner!().<<m>>(); }\n\
         fn call() { outer!()().<<m>>(); }\n",
    );
    assert_eq!(found, ["open", B_M]);
}

#[test]
fn a_macro_sees_no_variables_of_the_macro_whose_arguments_it_is_in() {
    let found = links_of(
        "macro_rules! own { ($e:expr) => {{ let x = B; $e }}; }\n\
         macro_rules! id { ($e:expr) => { $e }; }\n\
         macro_rules! passes { () => {{ let x = B; id!(x) }}; }\n\
         fn run() { let x = A; macro_rules! get { () => { x }; }\n\
             own!(get!().<<m>>()); own!(x.<<m>>()); passes!().<<m>>(); }\n",
    );
    assert_eq!(found, ["open", A_M, B_M]);
}

#[test]
fn a_macro_that_is_a_statement_declares_names_for_the_code_after_it() {
    let found = links_of(
        "mod inner { pub fn helper() -> super::B { super::B } }\n\
         fn helper() -> A { A }\n\
         macro_rules! variable { ($name:ident) => { let own = A; let $name = B; }; }\n\
         macro_rules! outer { ($name:ident) => { variable!($name); $name.<<m>>(); }; }\n\
         macro_rules! function { ($name:ident) => { fn $name() -> B { B } }; }\n\
         macro_rules! import { () => { use inner::helper; }; }\n\
         fn variables(one: A, own: B) { { variable!(one); one.<<m>>(); own.<<m>>(); } one.<<m>>(); }\n\
         fn passed(one: A) { outer!(one); one.<<m>>(); }\n\
         fn functions() { <<helper>>().<<m>>(); { function!(helper); helper().<<m>>(); } }\n\
         fn imports() { import!(); <<helper>>().<<m>>(); }\n",
    );
    let outer = "lib/helper().";
    let inner = "lib/inner/helper().";
    let expected = ["open", B_M, B_M, A_M, B_M, outer, A_M, "open", inner, B_M];
    assert_eq!(found, expected);
}

#[test]
fn items_in_the_arguments_of_a_macro_belong_to_their_block() {
    let found = links_of(
        "fn pick() -> A { A }\n\
         mod other { pub fn pick() -> super::B { super::B } }\n\
         fn run() {\n\
             assert!({ use other::<<pick>>; <<pick>>().<<m>>(); true });\n\
             assert!({ fn pick() -> B { B } <<pick>>().<<m>>(); true });\n\
             assert!({ use other::*; <<pick>>().<<m>>(); true });\n\
             <<pick>>().<<m>>();\n\
         }\n",
    );
    let other = ["lib/other/pick().", "lib/other/pick().", B_M];
    // A function declared inside a macro argument has no known return type.
    let unknown = ["open", "open"];
    let glob = ["lib/other/pick().", B_M];
    assert_eq!(
        found,
        [&other[..], &unknown, &glob, &["lib/pick().", A_M]].concat()
    );
}

#[test]
fn a_macro_from_outside_can_declare_the_names_in_its_call() {
    let found = links_of(
        "mod glob { pub struct Config; impl Config { pub fn m(&self) {} } }\n\
         mod user { use crate::glob::*; outside::declare!(Config); fn run(one: <<Config>>) {} }\n\
         mod check { use crate::glob::*; outside::assert_size!(Config, 0); fn run(one: <<Config>>) {} }\n\
         struct Outer(A); impl Outer { outside::delegate!(m); }\n\
         impl std::ops::Deref for Outer { type Target = A; fn deref(&self) -> &A { &self.0 } }\n\
         fn config() -> A { A }\n\
         fn run(outer: Outer) {\n\
             outer.<<m>>();\n\
             outer.0.<<m>>();\n\
             outside::let_assert!(Some(<<config>>) = None::<B>);\n\
             <<config>>.<<m>>();\n\
         }\n\
         fn after() { <<config>>().<<m>>(); }\n",
    );
    let items = ["open", "lib/glob/Config#"];
    let members = ["open", A_M];
    let variables = ["open", "open", "open"];
    let after = ["lib/config().", A_M];
    assert_eq!(found, [&items[..], &members, &variables, &after].concat());
}

#[test]
fn keys_and_values_of_json_are_expressions() {
    let found = links(&[(
        "src/lib.rs",
        "use outside::json;
        const KEY: &str = \"key\"; struct A; struct B;
        fn name(of: u8) -> String { todo!() }
        fn pick<T, U>(of: u8) -> u8 { of }
        fn run(one: u8) {
            json!({
                (<<name>>(one)): 1,
                <<KEY>>: { \"in\": <<name>>(1), (<<KEY>>): [1, { <<KEY>>: <<name>>(2) }] },
                \"list\": [<<pick>>::< <<A>>, <<B>> >(one), <<name>>(3)],
            });
            json!([{ \"a\": <<name>>(4) }, <<name>>(5)]);
            json!(<<name>>(6));
        }\n",
    )]);
    let (key, name) = ("lib/KEY.", "lib/name().");
    let object = [name, key, name, key, key, name];
    let list = ["lib/pick().", "lib/A#", "lib/B#", name];
    assert_eq!(found, [&object[..], &list, &[name; 3]].concat());
}

#[test]
fn lifetimes_labels_and_underscores_are_not_open() {
    let found = links(&[(
        "src/lib.rs",
        "struct Data { db: u8 }
        const _: () = ();
        fn run<'<<db>>>(one: &'<<db>> Data, two: outside::Of<'<<_>>, <<_>>>) {
            '<<db>>: loop { break '<<db>>; }
            outside::call!('<<db>> <<_>> <<db>>);
        }\n",
    )]);
    let last = found.len() - 1;
    assert_eq!(found[..last], ["nothing"; 8]);
    assert_eq!(found[last], "open");
}

#[test]
fn an_attempt_to_find_a_method_leaves_nothing_behind() {
    // Ambiguous integer multiplication needs fresh variables on retry. The pattern
    // also requires trying both owned and borrowed bindings for `list`.
    let found = links(&[(
        "src/lib.rs",
        "use std::ops::Mul;
        struct Meter; struct Of<T>(T); struct Held<T> { list: Of<T> }
        impl Mul<Meter> for u32 { type Output = Meter; }
        impl Mul<Meter> for u64 { type Output = Meter; }
        impl<T> Of<T> { fn go(&self) {} }
        fn run() {
            let length = 2 * Meter;
            match outside::get() { Held { list } => { list.<<go>>(); list.<<go>>(); } }
        }\n",
    )]);
    assert_eq!(found, ["lib/impl#[`Of<T>`]go()."; 2]);
}

#[test]
fn a_type_that_is_not_known_proves_nothing() {
    let found = links_of(
        "trait P { fn p(&self) {} } impl P for Vec<A> { fn p(&self) {} } impl P for [B] { fn p(&self) {} }\n\
         struct W<T>(T); impl W<A> { fn q(&self) {} } impl B { fn q(&self) {} }\n\
         impl<T> std::ops::Deref for W<T> { type Target = T; fn deref(&self) -> &T { &self.0 } }\n\
         impl<T> W<T> { fn any(&self) {} }\n\
         fn run(given: Vec<A>) {\n\
             W(outside::make()).<<q>>(); vec![outside::make()].<<p>>();\n\
             W(A).<<q>>(); W(B).<<q>>(); W(outside::make()).<<any>>();\n\
             given.<<p>>();\n\
             let made = given.iter().map(|_| B).collect::<Vec<_>>(); made.<<p>>();\n\
         }\n",
    );
    let unknown = ["open", "open"];
    let known = [
        "lib/impl#[`W<A>`]q().",
        "lib/impl#[`B[1]`]q().",
        "lib/impl#[`W<T>`]any().",
    ];
    let lists = [
        "lib/impl#[`P for Vec<A>`]p().",
        // Autoderef from `Vec` to its slice.
        "lib/impl#[`P for [B]`]p().",
    ];
    assert_eq!(found, [&unknown[..], &known, &lists].concat());
}

#[test]
fn arrays_of_different_lengths_are_different_types() {
    let found = links_of(
        "trait T { fn t(&self); }\n\
         impl T for [u8; 2] { fn t(&self) {} }\n\
         impl T for [u8] { fn t(&self) {} }\n\
         impl<const N: usize> T for [A; N] { fn t(&self) {} }\n\
         const N: usize = 4;\n\
         fn run(two: [u8; 0x2]) {\n\
             two.<<t>>(); [1u8, 2].<<t>>(); [0u8; 3].<<t>>(); [A, A].<<t>>(); [0u8; N].<<t>>();\n\
         }\n",
    );
    let two = "lib/impl#[`T for [u8; 2]`]t().";
    let any = "lib/impl#[`T for [A; _]`]t().";
    let expected = [two, two, "lib/impl#[`T for [u8]`]t().", any, "open"];
    assert_eq!(found, expected);
}

#[test]
fn a_derived_impl_does_not_hide_those_that_are_written_for_other_types() {
    let found = links_of(
        "#[derive(PartialEq)] pub struct C(u8);\n\
         impl PartialEq<A> for C { fn eq(&self, other: &A) -> bool { true } }\n\
         impl PartialEq<B> for C { fn eq(&self, other: &B) -> bool { true } }\n\
         #[derive(PartialEq)] pub struct D(u8);\n\
         fn run(c: &C, a: &A, b: &B, d: &D) {\n\
         c.<<eq>>(a); c.<<eq>>(b); c.<<eq>>(c); c.<<eq>>(unknown()); d.<<eq>>(d); }\n",
    );
    let written = |other| format!("lib/impl#[`PartialEq<{other}> for C`]eq().");
    let expected = [&written("A"), &written("B"), "outside", "open", "outside"];
    assert_eq!(found, expected);
}

#[test]
fn a_name_of_the_standard_library_has_the_symbol_of_what_it_means() {
    let found = symbols(&[(
        "src/lib.rs",
        "use std::collections::{<<HashMap>> as Map, HashSet};\n\
         fn run(a: &mut <<Map>><u8, u8>, b: &mut HashSet<u8>) {\n\
         a.<<insert>>(1, 2); b.<<insert>>(1); outside::get().<<insert>>(1);\n\
         let any = 1; any.<<pow>>(2); any.<<pow>>(2);\n\
         let one: Option<u8> = <<None>>; outside::call!(<<HashSet>> other);\n}\n",
    )]);
    let expected = [
        "outside rust . std/HashMap#",
        "outside rust . std/HashMap#",
        "outside rust . std/impl#[`HashMap<K, V, S>`]insert().",
        "outside rust . std/impl#[`HashSet<T, S>`]insert().",
        "outside rust . insert.",
        // An ambiguous numeric type prevents a method-specific symbol.
        "outside rust . pow.",
        "outside rust . pow.",
        "outside rust . std/Option#None#",
        // Opaque macro input may still refer to a project symbol.
        "open rust . HashSet.",
    ];
    // Ignore duplicate impl ordinals when comparing standard library paths.
    let found = found.iter().map(|symbol| symbol.replace("[2]`", "`"));
    let expected = expected.map(|symbol| format!("frigg {symbol}"));
    assert_eq!(found.collect::<Vec<_>>(), expected);
}

/// Re-exports share identity; distinct modules with the same name do not.
#[test]
fn core_and_alloc_are_other_crates_than_std() {
    let found = symbols(&[(
        "src/lib.rs",
        "use <<core>>::<<fmt>>::<<Debug>>;\nuse <<std>>::<<fmt>>::{self, <<Debug>> as _};\n\
         use core::<<marker>>::Send as _;\nuse std::<<marker>>::Send as _;\n\
         fn run(a: <<alloc>>::<<fmt>>::Error, b: <<fmt>>::Error) { use core::fmt; <<fmt>>::write(); }\n",
    )]);
    let expected = [
        "core/",
        "core/fmt/",
        "std/Debug#",
        "std/",
        "std/fmt/",
        "std/Debug#",
        "std/marker/",
        "std/marker/",
        "alloc/",
        "std/fmt/",
        "std/fmt/",
        "core/fmt/",
    ];
    assert_eq!(
        found,
        expected.map(|name| format!("frigg outside rust . {name}"))
    );
}

/// Missing macros and platform-specific APIs under `std` are still external.
#[test]
fn what_is_missing_in_the_standard_library_is_outside() {
    let found = links(&[(
        "src/lib.rs",
        "use alloc::<<format>>;\nuse std::<<os>>::<<unix>>::fs::OpenOptionsExt as <<Unix>>;\n\
         mod inner { use super::*; use std::arch::x86_64::*;\n\
         fn run(a: <<Own>>, b: <<Vec>><u8>, c: &dyn <<Unix>>) { <<format>>!(\"\"); <<_mm_pause>>(); } }\n\
         pub struct Own;\n\
         // The type and not the module.\n\
         use std::str;\ntrait T { fn t(&self); }\nimpl T for str { fn t(&self) {} }\n\
         fn run() { str::<<t>>(\"\"); }\n",
    )]);
    let own = "lib/Own#";
    let expected = [
        "outside",
        "outside",
        "outside",
        "outside",
        own,
        "outside",
        "outside",
        "outside",
        "open",
        "lib/impl#[`T for str`]t().",
    ];
    assert_eq!(found, expected);
}

#[test]
fn every_name_that_is_not_understood_is_open() {
    let found = links(&[(
        "src/lib.rs",
        "use outside::*;\nfn run(a: <<Unknown>>) { outside::call!(<<move>> || <<other>>); }\n",
    )]);
    assert_eq!(found, ["open", "nothing", "open"]);
}

#[test]
fn members_of_a_trait_from_outside_are_from_outside() {
    let found = links_of(
        "use outside::Stream;\n\
         pub trait Own { type Item; }\n\
         pub struct C(u8, pub A);\n\
         impl Stream for C { type Item = A; fn next(&self) -> Self::<<Item>> { self.<<1>> } }\n\
         impl Own for C { type Item = B; fn next(&self) -> Self::<<Item>> { B } }\n\
         fn one<T: Stream< <<Item>> = A>, U: Own< <<Item>> = B>>() -> <T as Stream>::<<Item>> {}\n\
         mod deep { made!(); impl Unknown for super::C { fn next() -> Self::<<Item>> {} } }\n",
    );
    let own = "lib/Own#Item#";
    assert_eq!(
        found,
        ["outside", "nothing", own, "outside", own, "outside", "open"]
    );
}

#[test]
fn a_project_can_implement_traits_for_types_from_outside() {
    let found = links_of(
        "use outside::Version;\n\
         pub trait Own { fn own() {} }\n\
         impl<T> Own for T {}\n\
         impl From<A> for Version { fn from(one: A) -> Self { made() } }\n\
         impl outside::Make<A> for Version { fn make() {} }\n\
         fn run() { <<Version>>::<<from>>(A); Version::<<own>>(); Version::<<make>>(); Version::<<m>>(); outside::<<new>>(); }\n",
    );
    assert_eq!(
        found,
        ["outside", "open", "open", "open", "outside", "outside"]
    );
}

#[test]
fn a_method_that_every_type_has_hides_those_behind_a_deref() {
    let found = links_of(
        "use std::any::Any;\n\
         impl B { fn type_id(&self) {} }\n\
         struct Outer(B);\n\
         impl std::ops::Deref for Outer { type Target = B; fn deref(&self) -> &B { &self.0 } }\n\
         fn run(outer: Outer) { outer.<<type_id>>(); outer.<<m>>(); B.<<type_id>>(); }\n",
    );
    assert_eq!(found, ["outside", B_M, "lib/impl#[`B[1]`]type_id()."]);
}

#[test]
fn an_argument_that_is_left_out_is_inferred_in_expressions() {
    let found = links_of(
        "struct List<T = A> { one: T } impl<T> List<T> { fn new(one: T) -> Self { List { one } } }\n\
         fn run(typed: List) { List::new(B).one.<<m>>(); typed.one.<<m>>(); }\n",
    );
    assert_eq!(found, [B_M, A_M]);
}

#[test]
fn cfg_chooses_between_members_with_one_name() {
    let found = links_of(
        "struct Pair { #[cfg(other)] part: B, #[cfg(not(other))] part: A }\n\
         enum Kind { #[cfg(other)] One(B), #[cfg(not(other))] One(A) }\n\
         #[cfg(other)] impl Pair { fn get(&self) -> B { B } }\n\
         #[cfg(not(other))] impl Pair { fn get(&self) -> A { A } }\n\
         fn run(pair: Pair, kind: Kind) {\n\
             pair.<<part>>.<<m>>(); pair.<<get>>().<<m>>();\n\
             match kind { Kind::<<One>>(one) => one.<<m>>() }\n\
         }\n\
         #[cfg(other)] fn removed(pair: Pair) { pair.<<part>>.<<m>>(); }\n",
    );
    let kept = [
        "lib/Pair#part.",
        A_M,
        "lib/impl#[`Pair[1]`]get().",
        A_M,
        "lib/Kind#One#",
        A_M,
    ];
    assert_eq!(found, [&kept[..], &["open", "open"]].concat());
}

#[test]
fn more_members_than_a_number_can_count_lead_to_no_wrong_one() {
    let variants = (0..=65_536).map(|number| format!("V{number},"));
    let variants = variants.collect::<String>();
    let source =
        format!("enum Many {{ {variants} }}\nfn run() {{ Many::<<V65536>>; Many::<<V7>>; }}\n");
    assert_eq!(links(&[("src/lib.rs", &source)]), ["open", "lib/Many#V7#"]);
    // `u16::MAX` is reserved for `NO_VARIANT`.
    let source = source.replace("<<V65536>>", "<<V65535>>");
    assert_eq!(links(&[("src/lib.rs", &source)]), ["open", "lib/Many#V7#"]);
}

#[test]
fn code_that_asks_for_endless_work_ends_and_leaves_names_open() {
    // Naive expansion and supertrait traversal both grow exponentially.
    let mut source = String::from("fn last() {}\n");
    for number in 0..40 {
        source += &format!(
            "macro_rules! m{number} {{ () => {{ m{0}!(); m{0}!(); }}; }}\n",
            number + 1
        );
    }
    source += "macro_rules! m40 { () => { last(); }; }\nfn run() { m0!(); }\nmod other;\n";
    for number in 0..400 {
        source += &format!(
            "trait T{number}: T{} + T{} {{ fn f{number}(&self); }}\n",
            number + 1,
            number + 2
        );
    }
    source += "trait T400 {} trait T401 {}\n";
    // Repetition lookahead can recursively probe subsequent repetitions.
    let parts = (0..20_000).map(|number| format!("$($n{number}:ident)* a "));
    let parts = parts.collect::<String>();
    source += &format!("macro_rules! ahead {{ ({parts}) => {{}}; }}\n");
    source += &format!("ahead!({});\n", "a ".repeat(20_000));
    // Deep module paths must not require proportional stack space.
    let path = |number: u32| format!("src/f{number}.rs");
    let chain = |number: u32| format!("#[path = \"f{}.rs\"] mod next;\n", number + 1);
    source += "#[path = \"f0.rs\"] mod next;\n";
    let mut files = vec![("src/lib.rs".to_owned(), source)];
    files.extend((0..3000).map(|number| (path(number), chain(number))));
    let other = "fn run() { crate::<<last>>(); }\n";
    files.push(("src/other.rs".to_owned(), other.to_owned()));
    let files = files.iter().map(|(path, text)| (&**path, &**text));
    let found = links(&files.collect::<Vec<_>>());
    assert_eq!(found, ["lib/last()."]);
}

#[test]
fn small_projects_that_ask_for_too_much_leave_all_names_open() {
    // Cyclic glob imports propagate every declaration to every module.
    let mut source = String::from("fn helper() {} fn run() { <<helper>>(); }\n");
    for number in 0..1200 {
        let names = (0..5).map(|name| format!("pub struct S{number}x{name};"));
        source += &format!(
            "pub mod m{number} {{ pub use super::m{}::*; {} }}\n",
            (number + 1) % 1200,
            names.collect::<String>()
        );
    }
    assert_eq!(links(&[("src/lib.rs", &source)]), ["open"]);
}

/// Worker scheduling may change which types finish before exhaustion, never the saved state.
#[test]
fn a_project_that_asks_for_too_many_types_has_the_same_state_in_every_run() {
    let mut source = format!("type A0<T> = ({});\n", "T, ".repeat(400));
    for number in 1..=5 {
        source += &format!("type A{number}<T> = A{}<T>;\n", number - 1);
    }
    source += &"const _: A5<u8> = 0;\n".repeat(40_000);
    source += "fn run() { <<run>>(); }\n";
    assert_eq!(links(&[("src/lib.rs", &source)]), ["open"]);
    let manifest = (MANIFEST.0.to_owned(), MANIFEST.1.to_owned());
    let texts = Texts::from([manifest, ("src/lib.rs".to_owned(), source)]);
    let state = run(&Rust, &texts, None).state;
    assert!((0..3).all(|_| run(&Rust, &texts, None).state == state));
}

#[test]
fn a_pattern_binds_by_reference_where_rust_does() {
    // By-value receivers select the inherent method; references select the trait method.
    let run = |body: &str| {
        let source = format!(
            "struct Of; struct In<T>(T); struct Named {{ of: Of }}
            impl Of {{ fn go(self) {{}} fn stay(&self) -> Of {{ Of }} }}
            trait Go {{ fn go(&self); }}
            impl Go for Of {{ fn go(&self) {{}} }}
            fn run(value: In<Of>, reference: &In<Of>, named: &Named) {{ {body} }}\n"
        );
        links(&[("src/lib.rs", &source)])
    };
    let (own, other) = ("lib/impl#[Of]go().", "lib/impl#[`Go for Of`]go().");
    for (body, expected) in [
        ("let In(a) = value; a.<<go>>();", own),
        ("let In(a) = reference; a.<<go>>();", other),
        ("let In(ref a) = value; a.<<go>>();", other),
        ("let In(mut a) = reference; a.<<go>>();", own),
        ("let &In(a) = reference; a.<<go>>();", own),
        ("let (In(a), _) = &(value, 1); a.<<go>>();", other),
        ("let ((mut a), _) = (reference, 1); a.0.<<go>>();", own),
        ("let Named { of } = named; of.<<go>>();", other),
        ("let Named { mut of } = named; of.<<go>>();", own),
        ("let Named { of: mut a } = named; a.<<go>>();", own),
        ("let [a, ..] = &[Of]; a.<<go>>();", other),
        // The external result may bind by value or by reference.
        ("let In(a) = outside::get(); a.<<go>>();", "open"),
        ("let Named { of } = outside::get(); of.<<go>>();", "open"),
        ("outside::each(|Named { of }| of.<<go>>());", "open"),
        (
            "let Named { of } = outside::get(); let a = of; a.<<go>>();",
            "open",
        ),
        (
            "let Named { of } = outside::get(); of.<<stay>>();",
            "lib/impl#[Of]stay().",
        ),
        (
            "let Named { of } = outside::get(); of.stay().<<go>>();",
            own,
        ),
        ("let Named { ref of } = outside::get(); of.<<go>>();", other),
    ] {
        assert_eq!(run(body), [expected], "{body}");
    }
}

#[test]
fn an_impl_for_something_unknown_is_not_the_only_one() {
    let source = "
        outside::make! { pub struct Big(4); }
        struct Small(u16); struct Text; struct Own(Small);
        impl From<Big> for u32 { fn from(_: Big) -> u32 { 0 } }
        impl From<Small> for u64 { fn from(_: Small) -> u64 { 0 } }
        #[derive(outside::From)] enum Any { Small(#[from] Small), Text }
        impl From<Text> for Any { fn from(_: Text) -> Any { Any::Text } }
        fn run(small: Small, text: Text) {
            u32::<<from>>(small.0);
            u64::<<from>>(small.0);
            u64::<<from>>(small);
            Any::<<from>>(text);
            Any::<<from>>(outside::get());
        }\n";
    let found = links(&[("src/lib.rs", source)]);
    let expected = [
        "open",
        "open",
        "lib/impl#[`From<Small> for u64`]from().",
        "lib/impl#[`From<Text> for Any`]from().",
        "open",
    ];
    assert_eq!(found, expected);
}

#[test]
fn a_possible_derive_does_not_hide_an_exact_conversion() {
    let source = "
        use std::path::Path;
        #[derive(outside::Tag)] enum Language { Text }
        struct Source;
        impl<P: AsRef<Path>> From<P> for Source { fn from(_: P) -> Self { Source } }
        impl From<Language> for Source { fn from(_: Language) -> Self { Source } }
        struct Mapping;
        impl Mapping {
            fn get(&self, path: &Path) -> Option<Language> { None }
            fn source(&self, path: &Path) -> Source {
                match self.get(path) {
                    None => Source::<<from>>(path),
                    Some(language) => Source::<<from>>(language),
                }
            }
        }
        fn unknown() { Source::<<from>>(outside::get()); }
    ";
    let generic = "lib/impl#[`From<P> for Source`]from().";
    let exact = "lib/impl#[`From<Language> for Source`]from().";
    assert_eq!(links(&[("src/lib.rs", source)]), [generic, exact, "open"]);
}

#[test]
fn competing_conversions_stay_open() {
    let source = "
        use std::path::Path;
        #[derive(outside::Tag)] struct Input;
        struct Output;
        impl From<Input> for Output { fn from(_: Input) -> Self { Output } }
        impl<T: AsRef<Path>> From<T> for Output { fn from(_: T) -> Self { Output } }
        fn run(input: Input) { Output::<<from>>(input); }
    ";
    // Even in broken code, neither a proven bound nor a second direct impl can be ignored.
    for extra in [
        "impl AsRef<Path> for Input { fn as_ref(&self) -> &Path { todo!() } }",
        "impl From<Input> for Output { fn from(_: Input) -> Self { Output } }",
    ] {
        let text = format!("{source}{extra}");
        assert_eq!(links(&[("src/lib.rs", &text)]), ["open"], "{extra}");
    }
    // The build script could disable the direct impl, leaving a generated bound.
    let script = ("build.rs", "fn main() {}\n");
    let text = source.replace("impl From<Input>", "#[cfg(direct)] impl From<Input>");
    assert_eq!(links(&[("src/lib.rs", &text), script]), ["open"]);
}

#[test]
fn a_type_at_the_end_of_a_very_long_header_is_not_guessed() {
    let variants = (0..5000).map(|number| format!("V{number}(Of<A>), "));
    let source = format!(
        "struct A; struct B; struct Of<T>(T);
        impl Of<A> {{ fn go(&self) {{}} }}
        trait Go {{ fn go(&self); }}
        impl Go for Of<B> {{ fn go(&self) {{}} }}
        enum Long {{ {}Last(Of<B>) }}
        fn run(long: Long) {{
            match long {{ Long::V0(x) => x.<<go>>(), Long::Last(x) => x.<<go>>(), _ => {{}} }}
        }}\n",
        variants.collect::<String>()
    );
    let found = links(&[("src/lib.rs", &source)]);
    assert_eq!(found, ["lib/impl#[`Of<A>`]go().", "open"]);
}

#[test]
fn code_that_is_nested_too_deeply_opens_only_its_own_names() {
    let (open, close) = ("(".repeat(1000), ")".repeat(1000));
    let source = format!(
        "fn seen() {{}}\nfn run() {{ <<seen>>(); {open}<<seen>>(){close}; <<seen>>(); }}\n"
    );
    let found = links(&[("src/lib.rs", &source)]);
    assert_eq!(found, ["lib/seen().", "open", "lib/seen()."]);
}
