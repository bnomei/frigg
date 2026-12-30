//! Rust incremental equivalence, unreadable inputs and nesting limits.

use frigg_scip::check::{self, Texts, run};
use frigg_scip_rust::Rust;

/// Each file part selects one variant or is omitted.
const FILES: &[(&str, &[&[&str]])] = &[
    (
        "Cargo.toml",
        &[&["[workspace]\nmembers = [\"base\", \"app\"]\n"]],
    ),
    (
        "base/Cargo.toml",
        &[
            &[
                "[package]\nname = \"base\"\nedition = \"2021\"\n",
                "[package]\nname = \"base\"\nedition = \"2015\"\n",
            ],
            &[
                "[features]\ndefault = [\"extra\"]\nextra = []\n",
                "[features]\nextra = []\n",
            ],
            &["[dependencies]\noutside = \"1\"\n"],
            &["[lib]\nname = \"basic\"\n"],
        ],
    ),
    (
        "app/Cargo.toml",
        &[
            &["[package]\nname = \"app\"\nedition = \"2021\"\n[dependencies]\n"],
            &["base = { path = \"../base\" }\n"],
            &[
                "other = { path = \"../base\", package = \"base\" }\n",
                "other = \"1\"\n",
            ],
        ],
    ),
    ("base/build.rs", &[&["fn main() {}\n"]]),
    (
        "base/src/lib.rs",
        &[
            // Textual macro scope depends on module declaration order.
            &[
                "macro_rules! local { () => { crate::shapes::Circle::new() }; }\n",
                "#[cfg(flag)] macro_rules! local { () => { crate::shapes::Circle::new() }; }\n",
                "#[macro_use] mod macros;\n",
                "outside::declare!(Circle, make);\n",
            ],
            &[
                "pub mod shapes;\n",
                "pub mod shapes { pub struct Circle; }\n",
            ],
            &[
                "macro_rules! local { () => { crate::shapes::Square::new() }; }\n",
                "#[cfg(not(flag))] macro_rules! local { () => { crate::shapes::Square::new() }; }\n",
            ],
            &["pub mod traits;\n"],
            &[
                "macro_rules! order { () => { crate::shapes::Circle::new() }; } mod order;\n",
                "mod order; macro_rules! order { () => { crate::shapes::Circle::new() }; }\n",
                "mod order { macro_rules! order { () => { crate::shapes::Square::new() }; } mod order; }\n",
            ],
            &[
                "pub(crate) use local as imported;\n",
                "pub(crate) use make as imported;\n",
            ],
            &[
                "mod hidden;\n",
                "pub mod hidden;\n",
                "#[path = \"shapes.rs\"] mod hidden;\n",
            ],
            &["pub use shapes::*;\n", "pub use outside::*;\n"],
            &[
                "pub use shapes::Circle as Round;\n",
                "pub use shapes::Square as Round;\n",
            ],
            &["pub use hidden::Circle;\n"],
            &["#[macro_use] mod macros;\n", "mod macros;\n"],
            &[
                "pub mod prelude { pub use crate::traits::Area; pub use crate::traits::Named as _; }\n",
                "pub mod prelude { pub use crate::traits::*; pub use outside::OtherExt; }\n",
            ],
            &[
                "pub fn make() -> Circle { Circle::new() }\n",
                "pub fn make() -> shapes::Square { shapes::Square::new() }\n",
                "pub fn make() -> impl traits::Area { Circle::new() }\n",
                "pub async fn make() -> Circle { Circle::new() }\n",
            ],
            &["pub fn make() -> u32 { 1 }\n"],
            &[
                "pub type Shape = shapes::Square;\n",
                "pub type Shape = shapes::Circle;\n",
                "pub type Shape<T = shapes::Circle> = Option<T>;\n",
            ],
        ],
    ),
    (
        "base/src/shapes.rs",
        &[
            &[
                "use crate::traits::*;\n",
                "use crate::traits::{Area, Named};\n",
            ],
            &[
                "#[derive(Clone, Default)] pub struct Circle { pub size: u32, pub inner: Square }\n",
                "#[derive(outside::Magic)] pub struct Circle { pub size: Square, inner: Square }\n",
                "pub struct Circle { #[cfg(flag)] pub size: Kind, #[cfg(not(flag))] pub size: Square, pub inner: Square }\n",
                "pub struct Circle<T = Square> { pub inner: T }\n",
                "pub trait Circle { fn new() -> Self; fn grow(&self) -> Square; }\n",
            ],
            &["pub struct Circle { size: u32 }\n"],
            &[
                "#[derive(Clone)] pub struct Square { pub size: u64, pub label: String }\n",
                "pub struct Square { pub size: Kind, pub label: u8 }\n",
            ],
            &[
                "pub enum Kind { Small, Large(Square), Named { size: Circle } }\n",
                "pub enum Kind { Large(Circle), Named { size: Square }, Small }\n",
            ],
            &[
                "impl Circle { pub fn new() -> Self { todo!() } pub fn grow(&mut self) -> &mut Square { &mut self.inner } }\n",
                "impl Circle { pub fn new() -> Self { todo!() } fn grow(&mut self) -> Circle { todo!() } }\n",
            ],
            &[
                "impl Square { pub fn new() -> Self { todo!() } pub fn grow(&mut self) -> Circle { Circle::new() } }\n",
                "impl Square { pub fn new() -> Self { todo!() } pub fn grow(self) -> Self { self } }\n",
            ],
            &[
                "impl Area for Circle { type Unit = Square; fn area(&self) -> Square { todo!() } }\n",
                "impl Area for Circle { type Unit = Kind; fn area(&self) -> Kind { todo!() } }\n",
            ],
            &[
                "impl Area for Square { type Unit = Circle; fn area(&self) -> Circle { todo!() } }\n",
            ],
            &[
                "impl std::ops::Deref for Circle { type Target = Square; fn deref(&self) -> &Square { &self.inner } }\n",
                "impl std::ops::Deref for Circle { type Target = Kind; fn deref(&self) -> &Kind { todo!() } }\n",
            ],
            &["impl From<Square> for Circle { fn from(square: Square) -> Self { todo!() } }\n"],
            &[
                "fn coded() { use crate::traits::{Coded, code}; code().sized(); [0u8, 1].sized(); }\n",
            ],
            &[
                "impl Circle { outside::delegate!(grow, area); }\n",
                "impl Circle { outside::delegate!(label); }\n",
            ],
            &[
                "fn by_order() { local!().grow().size; make!().grow().size; crate::imported!().grow(); }\n",
                "macro_rules! local { () => { Kind::Small }; } fn by_order() { local!().grow(); }\n",
            ],
            &[
                "#[cfg(feature = \"extra\")] impl Circle { pub fn extra(&self) -> Square { todo!() } }\n",
                "impl Circle { pub(crate) fn extra(&self) -> Square { todo!() } }\n",
            ],
            &[
                "#[cfg(not(feature = \"extra\"))] impl Circle { pub fn extra(&self) -> Kind { todo!() } }\n",
            ],
            &[
                "#[cfg(not(flag))] pub use self::Square as Twin;\n",
                "pub use self::Square as Twin;\n",
                "#[cfg(not(feature = \"extra\"))] pub use self::Square as Twin;\n",
            ],
            &[
                "#[cfg(flag)] pub use crate::hidden::Circle as Twin;\n",
                "#[cfg(flag)] pub struct Twin(pub Circle);\n",
                "#[cfg(feature = \"extra\")] pub use self::Circle as Twin;\n",
                "#[cfg(flag)] pub use outside::Twin;\n",
                "pub use outside::Twin;\n",
            ],
            &[
                "pub struct Holder<T = Twin> { pub twin: Twin, pub other: T }\n",
                "pub type Holder = Twin;\n",
            ],
        ],
    ),
    (
        "base/src/traits.rs",
        &[
            &[
                "pub trait Area { type Unit; fn area(&self) -> Self::Unit; fn twice(&self) -> Self::Unit { self.area() } }\n",
                "pub trait Area: Named { type Unit: Named; fn area(&self) -> crate::Shape; fn grow(&self); }\n",
                "pub trait Area where Self: outside::Other { type Unit; fn area(&self) -> Self::Unit; }\n",
            ],
            &[
                "pub trait Named { fn label(&self) -> crate::shapes::Square { todo!() } fn grow(&self) {} }\n",
                "pub trait Named { fn label(&self) -> u8 { 1 } const SIZE: crate::Circle; }\n",
            ],
            &[
                "impl<T: Area> Named for T {}\n",
                "impl<T> Named for T {}\n",
                "impl<T: Clone> Named for T {}\n",
            ],
            &[
                "impl Named for crate::shapes::Square {}\n",
                "impl Named for crate::shapes::Circle {}\n",
            ],
            &[
                "pub fn largest<T: Area>(from: &[T]) -> Option<&T> { from.first() }\n",
                "pub fn largest<T: Area>(from: &[T]) -> Option<T::Unit> { todo!() }\n",
            ],
            // Only the array length distinguishes the `code().sized()` impls.
            &[
                "pub fn code() -> [u8; 2] { [0; 2] }\n",
                "pub fn code() -> [u8; 3] { [0; 3] }\n",
            ],
            &[
                "pub trait Coded { fn sized(&self); }\nimpl Coded for [u8; 3] { fn sized(&self) {} }\n",
                "pub trait Coded { fn sized(&self); }\nimpl Coded for [u8; 2] { fn sized(&self) {} }\n",
            ],
        ],
    ),
    (
        "base/src/hidden.rs",
        &[
            &[
                "pub struct Circle { pub size: u8 }\n",
                "pub(crate) struct Circle { pub size: crate::shapes::Square }\n",
            ],
            &[
                "impl Circle { pub fn new() -> Circle { Circle { size: 1 } } pub fn grow(&self) {} }\n",
            ],
            &["pub(crate) fn helper() {}\n", "pub(super) mod helper {}\n"],
            &["mod inner { fn by_order() { local!().grow(); crate::imported!().size; } }\n"],
        ],
    ),
    (
        "base/src/order.rs",
        &[&["pub fn by_order() { order!().grow().size; }\n"]],
    ),
    (
        "base/src/order/order.rs",
        &[&["pub fn by_order() { order!().grow().size; }\n"]],
    ),
    (
        "base/src/macros.rs",
        &[
            &[
                "#[macro_export] macro_rules! shape { ($name:ident) => { pub struct $name { pub size: $crate::shapes::Square } }; }\n",
                "#[macro_export] macro_rules! shape { ($name:ident) => { pub struct $name; impl $name { pub fn grow(&self) -> $crate::Circle { $crate::make() } } }; }\n",
            ],
            &[
                "#[macro_export] macro_rules! make { () => { $crate::make() }; }\n",
                "macro_rules! make { () => { crate::shapes::Square::new() }; }\n",
            ],
            &[
                "#[macro_export] macro_rules! state { ($name:ident) => { let $name = $crate::make(); use $crate::shapes::Circle as Stated; }; }\n",
                "#[macro_export] macro_rules! state { ($name:ident) => { fn $name() {} use $crate::shapes::{Kind, Square as Stated}; }; }\n",
                "#[cfg(not(flag))] #[macro_export] macro_rules! state { ($name:ident) => { $crate::state!(@ $name); }; (@ $name:ident) => { let $name = $crate::shapes::Square::new(); }; }\n",
            ],
        ],
    ),
    (
        "app/src/main.rs",
        &[
            &[
                "mod user;\n",
                "mod user { pub fn run() { crate::free() } }\n",
                "mod loose; use loose as user;\n",
            ],
            &["use base::prelude::*;\n"],
            &["use base::*;\n", "use base::shapes::*;\n"],
            &["use other::{Circle, shapes::Kind};\n"],
            &[
                "base::shape!(Local);\n",
                "base::shape!(Local); outside::shape!(Circle);\n",
            ],
            &[
                "fn free() -> base::Circle { base::make!() }\n",
                "fn free() -> base::Shape { todo!() }\n",
            ],
            &[
                "fn main() { let mut one = free(); one.grow().size; one.area().grow(); one.label(); user::run(); }\n",
            ],
            &["fn uses(local: Local) { local.size.label; local.grow().size; }\n"],
        ],
    ),
    (
        "app/src/user.rs",
        &[
            &["use super::*;\n"],
            &["use base::shapes::{Circle, Kind, Square};\n"],
            &["use base::traits::{Area as Surface, largest};\n"],
            &[
                "pub fn run() { let shape = base::make(); shape.size; shape.grow(); shape.area(); shape.extra(); }\n",
            ],
            &[
                "pub fn pick(kind: Kind) { match kind { Kind::Small => {} Kind::Large(square) => { square.grow().size; } Kind::Named { size } => { size.inner.label.len(); } } }\n",
            ],
            &[
                "fn convert(square: Square) { let round: Circle = square.into(); round.label(); round.twice().size; round.grow().grow().size; }\n",
            ],
            &[
                "fn first(all: Vec<Circle>) { largest(&all).unwrap().grow(); all.iter().map(|one| one.area()).for_each(|unit| { unit.grow(); }); }\n",
            ],
            &[
                "fn kept(twin: base::shapes::Twin, holder: base::shapes::Holder) { twin.grow(); holder.twin.grow().size; #[cfg(flag)] let twin = holder.twin; #[cfg(flag)] twin.size; }\n",
            ],
            &[
                "#[cfg(flag)] mod removed { use base::shapes::{Holder, Twin}; fn run(twin: Twin, holder: Holder) { twin.grow(); holder.twin.grow().size; holder.other.size; } }\n",
                "#[cfg(not(flag))] mod removed { use base::shapes::Twin; fn run(twin: Twin) { twin.grow(); } }\n",
            ],
            &[
                "fn stated(one: Square) { one.grow(); base::state!(one); one.grow().size; Stated::new().grow(); }\n",
            ],
            &[
                "fn inner() { struct Circle { size: Square } fn make() -> Circle { todo!() } make().size.label; }\n",
            ],
            &[
                "fn made() { assert!({ use base::shapes::Twin; Twin::new().grow(); fn pick() {} pick(); true }); }\n",
                "fn made() { assert!({ use base::*; Shape::new().grow().size; true }); }\n",
            ],
            &[
                "fn known() { let all = vec![base::make()].into_iter().map(|one| one.grow()).collect::<Vec<_>>(); all.first().unwrap().size; }\n",
            ],
        ],
    ),
    (
        "app/src/loose.rs",
        &[&["pub fn run(circle: base::Circle) { circle.grow(); helper(); }\n"]],
    ),
    (
        "app/tests/run.rs",
        &[&[
            "use base::Round;\n#[test] fn works() { Round::new().grow().size; Round::new().inner.grow(); }\n",
        ]],
    ),
];

fn first_variants() -> Texts {
    let texts = FILES.iter().map(|(path, parts)| {
        let text = parts.iter().map(|variants| variants[0]);
        ((*path).to_owned(), text.collect())
    });
    texts.collect()
}

#[test]
fn a_condition_counts_although_all_symbols_stay_the_same() {
    let manifest = "[package]\nname = \"demo\"\nedition = \"2021\"\n";
    let shapes = "pub struct One; pub struct Two;\n\
                  impl One { pub fn grow(&self) {} } impl Two { pub fn grow(&self) {} }\n\
                  pub trait Area { type Unit; fn area(&self) -> Self::Unit; }\n\
                  macro_rules! make { () => { crate::One }; }\n";
    let user = "fn run(one: crate::One) { make!().grow(); crate::Area::area(&one).grow(); }\n";
    for (before, after) in [
        (
            "#[cfg(any())] macro_rules! make { () => { crate::Two }; }",
            "#[cfg(all())] macro_rules! make { () => { crate::Two }; }",
        ),
        (
            "impl Area for One { #[cfg(test)] type Unit = One; #[cfg(not(test))] type Unit = Two; }",
            "impl Area for One { #[cfg(not(test))] type Unit = One; #[cfg(test)] type Unit = Two; }",
        ),
    ] {
        let texts = |last: &str| {
            let shapes = format!("{shapes}{last}\nmod user;\n");
            Texts::from([
                ("Cargo.toml".to_owned(), manifest.to_owned()),
                ("src/lib.rs".to_owned(), shapes),
                ("src/user.rs".to_owned(), user.to_owned()),
            ])
        };
        let first = run(&Rust, &texts(before), None);
        let next = run(&Rust, &texts(after), Some(&first));
        let fresh = run(&Rust, &texts(after), None);
        assert_ne!(
            first.documents["src/user.rs"],
            fresh.documents["src/user.rs"]
        );
        assert!(next.documents == fresh.documents, "{after}");
    }
}

#[test]
fn a_macro_import_can_hide_an_implicit_write_in_another_file() {
    let mut files = Texts::from([
        (
            "Cargo.toml".into(),
            "[package]\nname = \"demo\"\nedition = \"2021\"\n[dependencies]\noutside = \"1\"\n"
                .into(),
        ),
        (
            "src/lib.rs".into(),
            "extern crate outside; mod user;".into(),
        ),
        (
            "src/user.rs".into(),
            "struct Out; impl Out { fn write_fmt(&mut self, _: std::fmt::Arguments) {} }\n\
            fn run(out: &mut Out) { writeln!(out); }"
                .into(),
        ),
    ]);
    let first = run(&Rust, &files, None);
    files.insert(
        "src/lib.rs".into(),
        "#[macro_use] extern crate outside; mod user;".into(),
    );
    let next = run(&Rust, &files, Some(&first));
    let fresh = run(&Rust, &files, None);
    assert_ne!(
        first.documents["src/user.rs"],
        fresh.documents["src/user.rs"]
    );
    assert_eq!(next.documents, fresh.documents);
}

#[test]
fn an_edit_leads_to_the_same_as_a_fresh_run() {
    check::edits(&Rust, FILES, 12);
}

#[test]
fn moved_code_leads_to_no_work_in_other_files() {
    check::moves(&Rust, &first_variants());
}

#[test]
fn an_unreadable_file_could_contain_anything() {
    // An unreadable manifest obscures features and edition. A missing trait can hide
    // an `&self` method that precedes an inherent `&mut self` method.
    let except = ["base/Cargo.toml", "base/src/traits.rs"];
    check::unreadable_files(&Rust, &first_variants(), &except);
}

#[test]
fn broken_code_ends_no_run() {
    check::broken_code(&Rust, &first_variants(), 40);
}

#[test]
fn a_broken_state_ends_no_run() {
    check::broken_states(&Rust, &first_variants(), 40);
}

#[test]
fn code_that_is_nested_too_deep_is_open() {
    let project = |body: &dyn Fn(usize) -> String| {
        let body = |depth: usize| {
            let shapes = "pub struct One { pub size: Two, pub one: Inner }\n\
                          pub struct Inner;\npub struct Two;\n\
                          impl One {\n    pub fn grow(self) -> One { self }\n}\n";
            let text = format!("{shapes}{}", body(depth));
            Texts::from([
                (
                    "Cargo.toml".to_owned(),
                    "[package]\nname = \"demo\"\nedition = \"2021\"\n".to_owned(),
                ),
                ("src/lib.rs".to_owned(), text),
            ])
        };
        check::nesting(&Rust, body);
    };
    let around = |before: &str, inner: &str, after: &str, depth: usize| {
        format!("{}{inner}{}", before.repeat(depth), after.repeat(depth))
    };
    // Nesting checks compare declaration text through the end of its line.
    project(&|depth| {
        let calls = around("(", "one", ".grow())", depth);
        format!("fn run(one: One) {{\n{calls}.size; }}\n")
    });
    project(&|depth| {
        let types = around("Vec<", "One", ">", depth);
        format!("fn run(one:\n{types}, other: One) {{ other.grow().size; }}\n")
    });
    project(&|depth| {
        let blocks = around("{ let one = one.grow();\n", "one.size;", " }", depth);
        format!("fn run(one: One) {{ {blocks} }}\n")
    });
    project(&|depth| {
        let modules = around(
            "mod inner {\n",
            "fn run(one: One) { one.grow(); }\n",
            " }",
            depth,
        );
        format!("{modules}\n")
    });
}
