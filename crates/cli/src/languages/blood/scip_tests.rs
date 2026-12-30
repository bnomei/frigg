//! Blood name resolution through the same SCIP overlay used by navigation requests.

use std::collections::BTreeMap;

use crate::graph::scip::{ScipMetadata, ScipWriter};
use crate::graph::{ScipEncoding, ScipResourceBudgets, SymbolGraph};
use frigg_scip::{File, OPEN_PREFIX};
use frigg_scip_blood::{Blood, MAX_DECLARATIONS};
use frigg_scip_codec::Resolver;

const CART: &str = "namespace shop.cart

pub const LIMIT: u8 = 3
pub struct Item { price: u64, tags: Vec<str> = [] }
pub struct Cart { items: Vec<Item> = [], count: u64 = 0 }
pub enum State { Open, Paid { by: str }, Failed(Item) }

pub trait Priced { fn total(p: Self) -> u64 }
impl Priced for Item { fn total(p: Item) -> u64 { p.price } }
impl Priced for Cart { fn total(c: Cart) -> u64 { c.count } }

pub fn Item.new(price: u64) -> Item { Item { price } }
pub fn Item.count(i: Item) -> u64 { i.tags.len() }
pub fn Cart.new() -> Cart { Cart {} }
pub fn Cart.find(c: Cart, price: u64) -> Option<Item> {
    for item in c.items { if item.price == price { return .Some(item.clone()) } }
    .None
}
";

const MAIN: &str = "namespace shop

pub service Clock { fn now() -> u64 }
pub layer Fixed: Clock { fn now() -> u64 { 7 } }

fn limit(value: u8) -> u8 {
    match value {
        cart.LIMIT => 1,
        _ => 0,
    }
}

fn helper() -> u64 { 1 }

fn inferred() -> u64 {
    let list = Vec.new()
    list.push(cart.Item.new(4))
    let helper = 2
    let sum = 0
    for item in list { sum += item.total() + item.count() }
    list.sort_by_key({ item => item.count() })
    sum + list[0].tags.len() + helper
}

fn patterns(state: cart.State, basket: cart.Cart) -> u64 {
    if basket.find(3) is .Some(found) && found.price > 2 { return found.total() }
    match state {
        .Open => basket.total(),
        .Paid { by } => by.len(),
        .Failed(item) => item.price,
    }
}

fn ticks() -> u64 needs { Clock } { Clock.now() + helper() }

fn main() {
    let basket = cart.Cart { count: 2 }
    provide { Fixed } { let _ = ticks() + basket.count + inferred() }
    let _ = patterns(.Open, basket)
    let _ = limit(1)
}
";

struct Indexed {
    files: Vec<(&'static str, &'static str)>,
    graph: SymbolGraph,
}

impl Indexed {
    fn new(files: &[(&'static str, &'static str)]) -> Self {
        let texts = files.iter().copied().collect::<BTreeMap<_, _>>();
        let inputs = texts
            .iter()
            .filter(|(path, _)| Blood.role_of(path).is_some())
            .map(|(&path, text)| File {
                path: path.to_owned(),
                bytes: text.len() as u64,
                signature: text.len() as u64,
            })
            .collect::<Vec<_>>();
        let metadata = ScipMetadata {
            tool_name: "frigg",
            tool_version: "0",
            project_root: "file:///shop",
        };
        let start = ScipWriter::new(Vec::new(), &metadata).and_then(ScipWriter::finish);
        let mut index = start.expect("the start of the index should be written");
        Blood
            .update(
                2,
                &inputs,
                &|path| Some(texts[path].to_owned()),
                None,
                &mut |_, document| {
                    index.extend(document.expect("a fresh index cannot reuse a document"));
                    Ok(())
                },
            )
            .expect("Blood index should build");
        let mut graph = SymbolGraph::default();
        let mut overlay = graph.scip_overlay("shop");
        overlay
            .add(
                "index.scip",
                ScipEncoding::Protobuf,
                std::io::Cursor::new(&*index),
                ScipResourceBudgets::unbounded(),
            )
            .expect("the index should load");
        overlay.finish();
        Self {
            files: files.to_vec(),
            graph,
        }
    }

    /// Where the last `name` in `code` leads: `cart.blood:4`, `unsettled`, or `nowhere`.
    fn target(&self, code: &str, name: &str) -> String {
        let mut places = self.files.iter().flat_map(|(path, source)| {
            let lines = (1..).zip(source.lines());
            lines.filter_map(move |(line, text)| {
                let column = text.find(code)? + code.rfind(name)? + 1;
                Some((*path, line, column))
            })
        });
        let place = places.next().expect("the code should be in the fixture");
        assert_eq!(places.next(), None, "`{code}` should be in one place");
        let (path, line, column) = place;
        let occurrences = self.graph.precise_occurrences_for_file("shop", path);
        let mut found = occurrences
            .iter()
            .filter(|found| (found.range.start_line, found.range.start_column) == (line, column));
        let Some(occurrence) = found.next() else {
            return "nowhere".to_owned();
        };
        assert_eq!(found.next(), None, "a name has one meaning");
        if occurrence.symbol == Blood.open_symbol(name) {
            return "unsettled".to_owned();
        }
        if occurrence.symbol == Blood.outside_symbol(name) {
            return "outside".to_owned();
        }
        let definition = self
            .graph
            .precise_definition_occurrence_for_symbol("shop", &occurrence.symbol)
            .expect("a referenced declaration should be in the index");
        format!("{}:{}", definition.path, definition.range.start_line)
    }
}

#[test]
fn names_lead_to_the_declarations_that_the_compiler_finds() {
    let files = [("cart.blood", CART), ("main.blood", MAIN)];
    let index = Indexed::new(&files);
    for (code, name, expected) in [
        ("impl Priced for Item", "Priced", "cart.blood:8"),
        ("list.push(cart.Item.new", "Item", "cart.blood:4"),
        ("list.push(cart.Item.new", "new", "cart.blood:12"),
        ("ticks() + basket", "ticks", "main.blood:34"),
        // `Vec.new()` gets its element type from `push`.
        ("sum += item.total()", "total", "cart.blood:8"),
        ("+ item.count() }", "count", "cart.blood:13"),
        ("item => item.count()", "count", "cart.blood:13"),
        ("list[0].tags", "tags", "cart.blood:4"),
        // `is` binds a name in the condition and after it.
        ("&& found.price", "price", "cart.blood:4"),
        ("return found.total()", "total", "cart.blood:8"),
        // Patterns take their variants and fields from the matched value.
        (".Open => basket", "Open", "cart.blood:6"),
        ("=> by.len()", "by", "main.blood:29"),
        (".Failed(item) => item.price", "price", "cart.blood:4"),
        ("patterns(.Open", "Open", "cart.blood:6"),
        ("cart.LIMIT =>", "LIMIT", "cart.blood:3"),
        ("{ Clock.now() +", "now", "main.blood:3"),
        ("+ helper() }", "helper", "main.blood:13"),
        ("ticks() + basket.count", "count", "cart.blood:5"),
        // The local `helper` shadows the function.
        ("tags.len() + helper", "helper", "main.blood:18"),
    ] {
        assert_eq!(index.target(code, name), expected, "`{name}` in `{code}`");
    }
    // The pattern defines the local used by `by.len()` and also references the variant field.
    let by = index
        .graph
        .precise_references_for_symbol("shop", "frigg blood . . shop/cart/State#Paid#by.");
    assert_eq!(by.len(), 1);
    assert_eq!(by[0].path, "main.blood");
    let place = &by[0].range;
    assert_eq!((place.start_line, place.start_column), (29, 17));
    let symbols = index
        .graph
        .precise_occurrences_for_file("shop", "main.blood");
    let mut symbols = symbols.iter().map(|occurrence| &occurrence.symbol);
    assert!(!symbols.any(|symbol| symbol.starts_with(OPEN_PREFIX)));
}

#[test]
fn implementations_are_linked_to_what_they_implement() {
    let files = [("cart.blood", CART), ("main.blood", MAIN)];
    let index = Indexed::new(&files);
    let implementations = |symbol: &str| {
        let kinds = [crate::graph::PreciseRelationshipKind::Implementation];
        let graph = &index.graph;
        graph
            .precise_relationships_to_symbol_by_kinds("shop", symbol, &kinds)
            .into_iter()
            .map(|relationship| relationship.from_symbol)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        implementations("frigg blood . . shop/cart/Priced#total()."),
        [
            "frigg blood . . `cart.blood`/`impl Priced for Cart`#total().",
            "frigg blood . . `cart.blood`/`impl Priced for Item`#total().",
        ]
    );
    assert_eq!(
        implementations("frigg blood . . shop/Clock#"),
        ["frigg blood . . shop/Fixed#"]
    );
    assert_eq!(
        implementations("frigg blood . . shop/Clock#now()."),
        ["frigg blood . . shop/Fixed#now(layer)."]
    );
}

#[test]
fn names_stay_unsettled_when_the_source_does_not_tell() {
    let broken = "namespace shop
fn broken() { let item = cart.Item.new(4); let ) = (; item.count() }
fn after() -> u64 { cart.Item.new(4).count() }
fn unknown(item: image.Picture) -> u64 { item.count() }
fn outside(item: image.Item) -> image.Item { item }
fn found() -> cart.Item { cart.Item.new(4) }
fn limit() -> cart.Item { found() }
fn untyped(limit) -> u64 { limit.price }
fn unfinished(price: u64) {
    let found = cart.Item.new(price
    found.count()
}
fn rebound(state: cart.Item) {
    let state = load(state
    state.count()
}
fn half(count: u64) {
    let limit = count as
    limit.half
    let found:
    found.half
}
";
    let open = "test \"starts with an open name\" { image.load(2).count() }\n";
    let files = [
        ("cart.blood", CART),
        ("broken.blood", broken),
        ("open.blood", open),
    ];
    let index = Indexed::new(&files);
    assert_eq!(index.target("load(2).count()", "count"), "unsettled");
    // The file definition prevents nearest-name fallback for open references.
    assert!(index.graph.is_file_of_own_index("shop", "open.blood"));
    assert_eq!(index.target("new(4).count()", "count"), "cart.blood:13");
    assert_eq!(index.target("for item in c.items", "items"), "cart.blood:5");
    assert_eq!(
        index.target("let item = cart.Item.new", "new"),
        "cart.blood:12"
    );
    // A missing parameter node must not redirect `limit` to the function.
    assert_eq!(index.target("{ limit.price", "limit"), "unsettled");
    // A missing `)` extends the initializer past the new `found` and `state` bindings.
    assert_eq!(index.target("found.count()", "found"), "nowhere");
    assert_eq!(index.target("found.count()", "count"), "unsettled");
    assert_eq!(index.target("state.count()", "count"), "unsettled");
    // Type positions must not resolve to the functions `limit` or `found`.
    assert_eq!(index.target("limit.half", "limit"), "unsettled");
    assert_eq!(index.target("found.half", "found"), "unsettled");
    // External `image.Item` must not resolve to `cart.Item`.
    assert_eq!(index.target("{ item.count() }", "count"), "unsettled");
    assert_eq!(index.target("-> image.Item", "Item"), "outside");
}

// Lookup order also applies to both forms of string interpolation.
#[test]
fn names_are_looked_up_in_the_order_of_the_compiler() {
    let cart = "namespace app.r#type

pub const LIMIT: u8 = 3
pub struct Broken { code: u64 }
pub struct Cart { items: u64 = 0 }

pub trait Counted { fn weight(c: Self) -> u64 }
impl Counted for Cart { fn weight(c: Cart) -> u64 { c.items } }

priv fn Cart.weigh(c: Cart) -> u64 { c.items }
pub fn Cart.size(c: Cart) -> u64 { helper(c) + c.weigh() }
pub fn Cart.total(c: Cart) -> u64 { size(c) }
fn helper(c: Cart) -> u64 { c.items }
fn load(n: u64) -> u64 fails { Broken } { if n > 1 { fail Broken { code: 1 } }; n }
pub fn label() -> str { \"at most $LIMIT or ${LIMIT}\" }
pub fn caught() -> u64 { load(1) catch { Broken => 2 } }
";
    let main = "fn size(n: u64) -> u64 { n }
fn helper(n: u64) -> u64 { n + size(n) }

namespace app

pub trait Weighed { fn weigh(c: Self) -> u64 }
impl Weighed for app.r#type.Cart { fn weigh(c: app.r#type.Cart) -> u64 { c.total() } }

fn main() {
    let cart = r#type.Cart { items: 2 }
    let _ = cart.weigh() + cart.weight() + helper(1)
    let _ = r#type.label()
    let _ = r#type.caught()
}
";
    let files = [("cart.blood", cart), ("main.blood", main)];
    let index = Indexed::new(&files);
    for (code, name, expected) in [
        // Namespace declarations shadow global functions.
        ("{ helper(c) +", "helper", "cart.blood:13"),
        ("+ helper(1)", "helper", "main.blood:2"),
        // Inside `Cart.total`, `size` can be `Cart.size`.
        ("{ size(c) }", "size", "cart.blood:11"),
        ("n + size(n)", "size", "main.blood:1"),
        // A private method shadows a trait method only in its own file.
        ("+ c.weigh()", "weigh", "cart.blood:10"),
        ("cart.weigh() +", "weigh", "main.blood:6"),
        ("r#type.label()", "label", "cart.blood:15"),
        // Capitalized patterns compare instead of binding a local.
        ("catch { Broken =>", "Broken", "cart.blood:4"),
        ("at most $LIMIT", "LIMIT", "cart.blood:3"),
        ("or ${LIMIT}", "LIMIT", "cart.blood:3"),
    ] {
        assert_eq!(index.target(code, name), expected, "`{name}` in `{code}`");
    }
}

#[test]
fn names_from_outside_are_those_that_the_project_cannot_declare() {
    // A derive can generate `Wire_for_Line` without a source declaration.
    let codec = "namespace shop.codec\n\npub trait Wire { }\npub struct Tag { }\n";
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
    let places = [
        ("image.Tag", "Tag"),
        ("codec.Wire_for_Line", "Wire_for_Line"),
        ("shop.codec.Wire_for_Tag", "codec"),
        ("u64.MAX", "MAX"),
        ("u64.wrapping_add", "wrapping_add"),
        ("str.len", "len"),
    ];
    let targets = |third: (&'static str, &'static str)| {
        let index = Indexed::new(&[("codec.blood", codec), ("main.blood", main), third]);
        places.map(|(code, name)| index.target(code, name))
    };
    let (out, open) = ("outside", "unsettled");
    assert_eq!(
        targets(("other.blood", "")),
        [out, open, open, out, out, out]
    );
    let (max, len) = ("std.blood:2", "std.blood:5");
    assert_eq!(
        targets(("std.blood", standard)),
        [out, open, open, max, out, len]
    );
    let long = &*long.leak();
    assert_eq!(
        targets(("long.blood", long)),
        [open, open, open, out, out, out]
    );
}

// Members must resolve both on a tagged string and on a `match` returning one.
#[test]
fn a_string_with_a_tag_has_the_type_that_its_tag_gives() {
    let markup = "namespace markup

pub struct Text { raw: str }
pub struct Bad { at: u64 }
pub struct Builder { raw: str }

@interpolator
pub fn begin(_holes: u64, _bytes: u64) -> Builder { Builder { raw: \"\" } }
pub fn Builder.lit(mut b: Builder, chunk: str) { b.raw.push(chunk) }
pub fn Builder.val(mut b: Builder, value: str) { b.raw.push(value) }
pub fn Builder.finish(move b: Builder) -> Text fails { Bad } {
    if b.raw.len() > 9 { fail Bad { at: 9 } }
    Text { raw: b.raw.clone() }
}
pub fn Text.is_empty(t: Text) -> bool { t.raw.is_empty() }
";
    let main = "fn name() -> str { \"x\" }
fn load(n: u64) -> u64 fails { markup.Bad } { if n > 1 { fail markup.Bad { at: n } }; n }

fn pick(n: u64) -> bool fails { markup.Bad } {
    let text = match n { 0 => markup\"a\"?, _ => markup\"b${markup\"${name()}\"?.raw}\"? }
    let code = { load(1)? } catch { markup.Bad { at } => at }
    let sum = 1 + load(2)? catch { markup.Bad { at } => at + n }
    text.is_empty() && markup\"c\"?.is_empty() && code == sum
}

test \"reads $name and ${...} as text\" { assert pick(0)? }
";
    let files = [("markup.blood", markup), ("main.blood", main)];
    let index = Indexed::new(&files);
    for (code, name, expected) in [
        ("=> markup\"a", "markup", "markup.blood:8"),
        ("_ => markup\"b", "markup", "markup.blood:8"),
        ("${name()}", "name", "main.blood:1"),
        ("\"?.raw", "raw", "markup.blood:3"),
        ("text.is_empty()", "is_empty", "markup.blood:15"),
        ("\"c\"?.is_empty()", "is_empty", "markup.blood:15"),
        ("{ load(1)", "load", "main.blood:2"),
        ("catch { markup.Bad { at } => at }", "Bad", "markup.blood:4"),
        (
            "catch { markup.Bad { at } => at + n",
            "Bad",
            "markup.blood:4",
        ),
    ] {
        assert_eq!(index.target(code, name), expected, "`{name}` in `{code}`");
    }
}

#[test]
fn a_type_parameter_belongs_to_its_own_declaration() {
    let source = "namespace shop
pub struct Line { price: u64 }
pub fn Line.total(l: Line) -> u64 { l.price }
pub trait Priced { fn total(p: Self) -> u64 }
pub enum Slot<T> { Empty, Full(T) }
fn own<T: Priced>(own: T) -> u64 { own.total() }
fn known<T: Priced>(other: T) -> u64 {
    let known = Slot<Line>.Empty
    if known is .Full(a) { a.total() } else { 0 }
}
fn unknown<T: Priced>(other: T) -> u64 {
    let unknown = Slot.Empty
    if unknown is .Full(b) { b.total() } else { 0 }
}
";
    let index = Indexed::new(&[("main.blood", source)]);
    assert_eq!(index.target("own.total()", "total"), "main.blood:4");
    assert_eq!(index.target("a.total()", "total"), "main.blood:3");
    assert_eq!(index.target("b.total()", "total"), "unsettled");
}

#[test]
fn attributes_are_words_of_the_compiler_or_traits() {
    let source = "namespace shop
trait Wire { }
fn inline() { }
fn always() { }
fn plan() { }
@inline(always) fn one() { }
@derive(Wire) struct Line { @Wire(plan: plan) price: u64 }
@deriver(plan) trait Other { }
fn note() -> str { \"\"\"after $LIMIT, not \\$LIMIT\"\"\" }
const LIMIT: u8 = 3
";
    let index = Indexed::new(&[("main.blood", source)]);
    assert_eq!(index.target("@inline(", "inline"), "nowhere");
    assert_eq!(index.target("@inline(always", "always"), "nowhere");
    assert_eq!(index.target("@derive(Wire", "Wire"), "main.blood:2");
    assert_eq!(index.target("{ @Wire", "Wire"), "main.blood:2");
    assert_eq!(index.target("(plan: plan", "plan"), "main.blood:5");
    assert_eq!(index.target("@deriver(plan", "plan"), "main.blood:5");
    // The parser emits one node for the entire block string.
    assert_eq!(index.target("after $LIMIT", "LIMIT"), "main.blood:10");
    assert_eq!(index.target("not \\$LIMIT", "LIMIT"), "nowhere");
}

#[test]
fn a_declaration_next_to_a_syntax_error_is_not_a_use() {
    // A tagged string after `=>` triggers grammar recovery.
    let source = "namespace shop
fn all(filter: Filter) -> u8 {
    match filter { .Open => sql\"a, b\", }
}
fn one(id: i64) -> u8 { 1 }
";
    let files = [("main.blood", source)];
    let index = Indexed::new(&files);
    assert_eq!(index.target("fn one(", "one"), "main.blood:5");
}

#[test]
fn programs_that_repeat_a_name_use_their_own_declaration() {
    let one = "namespace app
fn main() { run() }
fn run() { }
";
    let two = "namespace app
fn run() { }
pub fn start() { run() }
";
    let three = "fn run() { }
namespace app
fn other() { run(); start() }
";
    let files = [
        (
            "one/package.blood",
            "Package {\n    name: \"one\"\n    entry: \"app.main\"\n    deps: [Dep { name: \"two\" }]\n}\n",
        ),
        ("one/main.blood", one),
        (
            "two/package.blood",
            "Package { name: \"two\", entry: \"app.start\" }\n",
        ),
        ("two/main.blood", two),
        ("three.blood", three),
        (
            "four/package.blood",
            "Package { name: \"four\", entry: \"app.run }\n",
        ),
        (
            "five/package.blood",
            "Package { name: \"five\", src: \"src\", entry: \"shop.open\" }\n",
        ),
        ("five/src/main.blood", "namespace shop\nfn open() { }\n"),
        ("five/bench/main.blood", "namespace shop\nfn open() { }\n"),
    ];
    let index = Indexed::new(&files);
    assert_eq!(index.target("main() { run()", "run"), "one/main.blood:3");
    assert_eq!(index.target("start() { run()", "run"), "two/main.blood:2");
    // Ambiguity across packages blocks fallback to the global `run`.
    assert_eq!(index.target("other() { run()", "run"), "unsettled");
    assert_eq!(index.target("; start()", "start"), "two/main.blood:3");

    // Only the manifest entry point is a source reference.
    assert_eq!(index.target("\"app.main", "main"), "one/main.blood:2");
    assert_eq!(index.target("\"app.start", "start"), "two/main.blood:3");
    assert_eq!(index.target("\"shop.open", "open"), "five/src/main.blood:2");
    for (code, name) in [
        ("Dep {", "Dep"),
        ("deps: [Dep", "deps"),
        ("\"one\"", "one"),
        ("\"app.run }", "run"),
    ] {
        assert_eq!(index.target(code, name), "nowhere");
    }
}

#[test]
fn sources_that_nest_without_end_cost_only_their_own_names() {
    let wide = "Alias0<(T, T, T, T, T, T, T, T, T, T, T, T, T, T, T, T, T, T, T, T)>";
    let mut source = "namespace shop
type Round = Trip
type Trip = Tour
type Tour = Round
type Growing<T> = Growing<Vec<T>>
fn total() -> u64 { 1 }
fn round(a: Round) -> u64 { a.total() }
fn growing(b: Growing<u8>) -> u64 { b.total() }
fn wide(c: Alias9<u8>) -> u64 { for d in c { d.total() }; 1 }
fn after() -> u64 { total() }
type Alias0<T> = Vec<[T]>
"
    .to_owned();
    for number in 1..10 {
        let next = wide.replace("Alias0", &format!("Alias{}", number - 1));
        source.push_str(&format!("type Alias{number}<T> = {next}\n"));
    }
    let path = ".a".repeat(50_000);
    source.push_str(&format!("fn long() {{ source{path} }}\n"));
    source.push_str(&format!(
        "@source{path}\n@derive(source{path})\nstruct S {{ }}\n"
    ));
    let deep = "Vec<".repeat(5_000) + "u8" + &">".repeat(5_000);
    source.push_str(&format!("fn deep(e: {deep}) {{ }}\n"));
    let conditions = "if ".repeat(100) + "true" + &" { true }".repeat(100);
    source.push_str(&format!("fn conditions() {{ {conditions} }}\n"));
    source.push_str("fn last() -> u64 { total() + 1 }\n");
    // Repeated `return` tokens exercise the parser's work limit on quadratic input.
    let endless = format!("fn endless() {{ {}total() }}\n", "return ".repeat(2_000));
    let files = [
        ("main.blood", &*source.leak()),
        ("endless.blood", &*endless.leak()),
    ];
    let index = Indexed::new(&files);
    for code in ["a.total()", "b.total()", "d.total()", "return total()"] {
        assert_eq!(index.target(code, "total"), "unsettled", "`{code}`");
    }
    for code in ["{ total() }", "{ total() +"] {
        assert_eq!(index.target(code, "total"), "main.blood:6", "`{code}`");
    }
}

#[test]
fn a_file_with_too_many_declarations_is_like_one_that_nobody_can_read() {
    let main = "fn main(e: E) { helper() e.f() start() }\nfn helper() { }\n";
    let large = format!(
        "fn start() {{ }}\nstruct S {{ {} }}\n",
        "a:E,".repeat(MAX_DECLARATIONS)
    );
    let index = Indexed::new(&[("large.blood", large.leak()), ("main.blood", main)]);
    assert_eq!(index.target("{ helper()", "helper"), "main.blood:2");
    assert_eq!(index.target("e.f() start()", "start"), "unsettled");
}

#[test]
fn a_type_with_thousands_of_traits_costs_only_the_names_after_it() {
    let mut traits = "struct S { }\nfn helper() { }\n".to_owned();
    for number in 0..3_000 {
        traits.push_str(&format!("trait T{number} {{ fn f{number}(s: Self) }}\n"));
        traits.push_str(&format!(
            "impl T{number} for S {{ fn f{number}(s: S) {{ }} }}\n"
        ));
    }
    let files = [
        ("traits.blood", &*traits.leak()),
        (
            "main.blood",
            "fn main(s: S) {\n    helper()\n    s.f7()\n    let _ = helper()\n}\n",
        ),
    ];
    let index = Indexed::new(&files);
    assert_eq!(index.target("    helper()", "helper"), "traits.blood:2");
    assert_eq!(index.target("s.f7()", "f7"), "unsettled");
    assert_eq!(index.target("_ = helper()", "helper"), "unsettled");
}
