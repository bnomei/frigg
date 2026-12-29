//! What names lead to in small projects.
//!
//! `§` and a word follow some names. All places with one word are about one thing, whose
//! declaration is among them. `§?` follows names that are open, and `§-` those that nothing in the
//! project declares.

use std::collections::{BTreeMap, BTreeSet};

use frigg_scip::check::{Texts, run};
use frigg_scip::{File, Guess, Language, Occurrence, Place, update};
use frigg_scip_jvm::Jvm;

const UNREADABLE: &str = "Nobody can read this.";

/// The words in a text with the lines and columns in front of them, and the text without them.
fn marks(text: &str) -> (String, Vec<(u32, u32, String)>) {
    let mut plain = String::new();
    let mut marks = Vec::new();
    let mut parts = text.split('§');
    plain += parts.next().unwrap_or_default();
    for part in parts {
        let (word, rest) = match part.find(|char: char| !char.is_alphanumeric()) {
            Some(0) => part.split_at(1),
            end => part.split_at(end.unwrap_or(part.len())),
        };
        let line = plain.matches('\n').count();
        let column = plain.rsplit('\n').next().unwrap_or_default().len();
        marks.push((line as u32, column as u32, word.to_owned()));
        plain += rest;
    }
    (plain, marks)
}

#[track_caller]
fn check(files: &[(&str, &str)]) {
    check_unfinished(files, 0);
}

/// `count` is how many of the files cannot be read or followed completely. Those with the text
/// [`UNREADABLE`] are listed, but nobody gets their text.
#[track_caller]
fn check_unfinished(files: &[(&str, &str)], count: usize) {
    let mut texts = Texts::new();
    let mut expected = BTreeMap::new();
    for (path, text) in files {
        let (plain, marks) = marks(text);
        texts.insert((*path).to_owned(), plain);
        expected.insert(*path, marks);
    }
    let listed = texts.keys().map(|path| File {
        path: path.clone(),
        bytes: 0,
        signature: 0,
    });
    let listed = listed.collect::<Vec<_>>();
    let read = |path: &str| texts.get(path).filter(|text| *text != UNREADABLE).cloned();
    let mut documents = BTreeMap::new();
    let take = |path: &str, document| {
        documents.extend(Some(path.to_owned()).zip(document));
        Ok(())
    };
    let updated = update(&Jvm, 4, &listed, read, None, |document| document, take);
    let (_, summary) = updated.expect("nothing here can fail");
    assert_eq!(summary.unfinished, count);
    let is_at = |place: Place, line: u32, column: u32| {
        (place.end_line, place.end_column) == (line, column) && place.start_line == line
    };
    let mut declared = BTreeMap::<String, BTreeSet<String>>::new();
    let mut used = Vec::new();
    for (path, marks) in &expected {
        let document = &documents[*path];
        for (line, column, word) in marks {
            let here = document.occurrences.iter();
            let here = here.filter(|occurrence| is_at(occurrence.place, *line, *column));
            let symbol = |number: u32| match &document.symbols[number as usize] {
                local if local.starts_with("local ") => format!("{path} {local}"),
                symbol => symbol.clone(),
            };
            let (own, others) =
                here.partition::<Vec<&Occurrence>, _>(|occurrence| occurrence.is_definition);
            let at = format!("{path}:{}:{column} §{word}", line + 1);
            let others = others.iter().map(|other| symbol(other.symbol));
            let mut others = others.collect::<BTreeSet<_>>();
            // `new T()` is about the class too.
            let made = others
                .iter()
                .filter_map(|symbol| symbol.split_once("`<init>`"));
            let made = made.map(|(class, _)| class.to_owned()).collect::<Vec<_>>();
            others.retain(|symbol| !made.contains(symbol));
            if own.is_empty() {
                used.push((at, word, others));
            } else {
                let own = own.iter().map(|own| symbol(own.symbol));
                declared.entry(word.clone()).or_default().extend(own);
            }
        }
    }
    for (at, word, symbols) in used {
        let is_open = |symbol: &String| symbol.contains("open jvm");
        match word.as_str() {
            "?" => assert!(symbols.iter().any(is_open), "{at}: {symbols:?}"),
            "-" => assert!(symbols.is_empty(), "{at}: {symbols:?}"),
            _ => {
                let declared = declared.entry(word.clone()).or_default();
                let is_right = !symbols.is_empty() && symbols.is_subset(declared);
                assert!(is_right, "{at}: {symbols:?} instead of {declared:?}");
            }
        }
    }
}

/// Types the part between `«` and `»` letter by letter, with and without the rest of the file. Until
/// it is finished, names have to lead to the same as afterwards, or be open.
#[track_caller]
fn check_typing(files: &[(&str, &str)]) {
    let empty = run(&Jvm, &Texts::new(), None);
    let mut texts = Texts::new();
    let mut typed = None;
    for (path, text) in files {
        if let Some((before, rest)) = text.split_once('«') {
            let (part, after) = rest.split_once('»').expect("the end of the typed part");
            typed = Some((*path, before, part, after));
        }
        texts.insert((*path).to_owned(), text.replace(['«', '»'], ""));
    }
    let (path, before, part, after) = typed.expect("a typed part");
    // The names that refer to something by file, line and column, with what they lead to.
    let links = |texts: &Texts| {
        let run = run(&Jvm, texts, Some(&empty));
        let mut links = BTreeMap::<(String, u32, u32), BTreeSet<String>>::new();
        for (path, document) in run.documents {
            for occurrence in &document.occurrences {
                if occurrence.is_definition {
                    continue;
                }
                let place = occurrence.place;
                let at = (path.clone(), place.start_line, place.start_column);
                let symbol = document.symbols[occurrence.symbol as usize].clone();
                links.entry(at).or_default().insert(symbol);
            }
        }
        links
    };
    let finished = links(&texts);
    let first = before.matches('\n').count() as u32;
    let lines = part.matches('\n').count() as u32;
    // Every letter takes long. `TYPING=1` looks at all of them.
    let step = if std::env::var("TYPING").is_ok() {
        1
    } else {
        9
    };
    let ends = part.char_indices().map(|(at, _)| at).skip(1).step_by(step);
    for end in ends {
        for rest in [after, ""] {
            let mut texts = texts.clone();
            texts.insert(path.to_owned(), format!("{before}{}{rest}", &part[..end]));
            let now = links(&texts);
            let typed = part[..end].matches('\n').count() as u32;
            for ((file, line, column), symbols) in &finished {
                let line = match file == path && *line >= first {
                    true if *line <= first + lines || rest.is_empty() => continue,
                    true => line - lines + typed,
                    false => *line,
                };
                let found = now.get(&(file.clone(), line, *column));
                // What comes later in the file is not declared without its rest.
                let is_right = found.map_or(rest.is_empty(), |found| {
                    found == symbols || found.iter().any(|symbol| symbol.contains("open jvm"))
                });
                let state = &part[..end];
                assert!(
                    is_right,
                    "{state:?} {file}:{}:{column} {found:?} instead of {symbols:?}",
                    line + 1
                );
            }
        }
    }
}

#[test]
fn java_finds_names_in_classes_packages_and_imports() {
    check(&[
        (
            "src/main/java/lib/Shape.java",
            "package lib;
public interface Shape§shape { int size§size(); Shape§shape grow§grow();
  class Inner§inner { public Shape value§value; } }
class Hidden { }",
        ),
        (
            "src/main/java/lib/Tools.java",
            "package lib;
public class Tools { public static final int LIMIT§limit = 1; public static void run§run() {} }",
        ),
        (
            "src/main/java/app/Main.java",
            "package app;
import lib.Shape§shape;
import lib.*;
import static lib.Tools.run§run;
class Main implements Shape§shape {
  int size§field;
  public int size§own() { return size§field + this.size§field + Tools.LIMIT§limit; }
  public Shape grow() { run§run(); Inner§inner in§in = null; return in§in.value§value.grow§grow(); }
  void shadow(Main size§main) { size§main.size§field = size§main.size§own(); Hidden h§hidden; }
  String text() { return toString§-() + String.valueOf§-(size§field); }
}",
        ),
    ]);
}

#[test]
fn java_picks_one_of_several_methods() {
    check(&[(
        "A.java",
        "import outside.Thing;
class A<T extends A<T>> {
  void one§int(int a) {} void one§long(long a) {} void one§object(Object a) {} void one§text(String a) {}
  void many§none() {} void many§rest(Object... a) {}
  void calls(byte b, char c, Integer i, Thing t) {
    one§int(1); one§long(1L); one§int(b); one§int(c); one§object(i > 0 ? this : null); one§text(\"\" + 1);
    one§object(1.0); many§none(); many§rest(1, 2); one§object(t); one§?(t.get()); two§two(t); two§known(new B());
  }
  void two§known(B b) {} void two§two(Object a) {}
  T self§self() { return null; }
  static <E extends A<?>> E same§same(E a) { return a; }
  void generic(B b) { same§same(b).own§own(); b.self§self().own§own(); }
  void use§one(java.util.function.Function<B, A> a) {} void use§none(java.util.function.Supplier<B> a) {}
  void lambdas() { use§one(b -> { b.own§own(); return b; }); use§none(() -> null); make§make(B§b::new); }
  void make§make(java.util.function.Supplier<B> a) {}
}
class B§b extends A<B§b> { B§b() {} void own§own() {} }",
    )]);
}

#[test]
fn java_follows_types_through_the_library() {
    check(&[(
        "A.java",
        "import java.util.*;
class A { A next§next; List<A> all; Map<String, List<A>> named; int size§size;
  void loops() {
    for (A a : all) a.next§next = null;
    for (var entry : named.entrySet()) entry.getValue().get(0).next§next.size§size++;
    all.stream().filter(a -> a.size§size > 0).map(a -> a.next§next).findFirst().get().size§size = 1;
    Collections.sort(all, (a, b) -> a.next§next.size§size - b.size§size);
    if (all.get(0) instanceof A one && one.size§size > 0) one.next§next = one;
    Object o = all; switch (o) { case B b when b.x§x > 0 -> b.next§next = null; default -> {} }
  } }
class B extends A { int x§x; }",
    )]);
}

#[test]
fn what_can_mean_several_things_is_open() {
    check(&[
        (
            "src/main/java/a/A.java",
            "package a;
import outside.Base;
import b.*; import c.*;
class A extends Base { int own§own; Both§? both;
  void f(int size§local) { own§own = size§local; other§?(); twice§?(1);
    new Base() { void g() { own§? = size§?; } }; }
  void twice(int a) {} void twice(int b) {} }
class Known { int own§known; void f(int size§size) { own§known = size§size; } }",
        ),
        (
            "src/main/java/a/Other.java",
            "package a; class Other { int size; void other() {} void one§one() {} void f() { one§one(); } }",
        ),
        ("src/main/java/b/Both.java", "package b; public class Both {}"),
        ("src/main/java/c/Both.java", "package c; public class Both {}"),
        (
            "src/main/kotlin/a/Use.kt",
            "package a
import outside.thing
class Use { fun shared() {}; fun only§only() {}; val name§name = 1
  fun f() { val a: Second = thing { shared§?(); only§only(); name§name }; thing.run { only§?() }; thing.shared§-() } }
class Second { fun shared() {} }",
        ),
    ]);
}

#[test]
fn kotlin_finds_members_extensions_and_operators() {
    check(&[
        (
            "src/main/kotlin/lib/Shapes.kt",
            "package lib
interface Shape§shape { val size§size: Int; fun grow§grow(): Shape§shape = this }
class Circle§circle(override val size§csize: Int, val next: Circle§circle? = null) : Shape {
  operator fun plus(other: Circle) = Circle§circle(size§csize + other.size§csize)
  operator fun component1() = this
  companion object { val UNIT§unit = Circle(1); fun make§make() = UNIT§unit } }
fun Shape.grow(by§by: Int): Shape = if (by§by > 0) grow§grow() else this
fun Shape.twice§twice() = grow§grow().grow§grow()
val Shape.half§half get() = size§size / 2
typealias Round§round = Circle",
        ),
        (
            "src/main/kotlin/app/Main.kt",
            "package app
import lib.*
import lib.twice§twice as two§twice
fun main(shape: Shape§shape, any: Any) {
  val (a§a) = Circle.make§make() + Circle.UNIT§unit
  a§a.size§csize; a§a.next?.size§csize; a§a.two§twice().half§half
  if (any is Circle && any.size§csize > 0) any.next!!.size§csize
  val round: Round§round = Circle(1); round.size§csize
  with(shape) { size§size; two§twice(); this.grow§grow() }
  listOf(shape).map { it.grow§grow() }.first().size§size
  shape.let { inner§inner -> inner§inner.size§size }
  when (any) { is Shape -> any.size§size; !is Circle -> return }
  val lazily by lazy { Circle(2) }; lazily.size§csize
  println§-(shape)
}",
        ),
    ]);
}

#[test]
fn kotlin_knows_the_receiver_of_a_lambda() {
    check(&[(
        "A.kt",
        "class Outer { val name§outer = 1; fun go§go() {}
  fun build§build(block§block: Inner.() -> Unit) { Inner().block() }
  fun run() { build§build { name§inner; go§go(); this@Outer.name§outer; also { it.name§inner } } } }
class Inner { val name§inner = \"\" }
fun <T> T.change§change(block: T.() -> Unit): T = this
val made§made = Outer().change§change { name§outer; go§go() }.name§outer",
    )]);
}

#[test]
fn an_import_does_not_win_for_an_unknown_receiver() {
    check(&[
        (
            "a/Tools.kt",
            "package a
object Tools { fun String.path§path() = 1; val String.long§long get() = 1; fun String.only§only() = 1 }",
        ),
        (
            "b/Own.kt",
            "package b
class Buffer
fun Buffer.path§own() = 2
val Buffer.long§longer get() = 2",
        ),
        (
            "b/Use.kt",
            "package b
import a.Tools.long§long
import a.Tools.only§only
import a.Tools.path§path
import outside.thing
class Half : outside.Thing()
class Whole
val Half.long get() = 3
val Whole.long§whole get() = 3
fun Half.path() = 3
fun use(buffer: Buffer, half: Half, whole: Whole) {
  thing().path§?(); thing().long§?; thing().only§?()
  half.long§?; half.path§?(); whole.long§whole
  \"\".path§path(); \"\".long§long; buffer.path§own(); buffer.long§longer
}",
        ),
    ]);
}

#[test]
fn private_members_stay_in_their_class() {
    check(&[
        (
            "a/Outer.java",
            "package a;
class Outer {
  void hidden§outer() {}
  static class A { private void hidden§own() {} void f(B b) { hidden§own(); ((A) b).hidden§own(); } }
  static class B extends A { void f() { hidden§outer(); super.hidden§own(); } } }
class Many { private void many§int(int a) {} void many§long(long a) {} void f() { many§int(1); } }
class Uses { void f(Many many) { many.many§long(1); } }",
        ),
        (
            "a/Hides.kt",
            "package a
import a.Hides.Companion.LIMIT§limit
class Hides { private fun one§member() {}; fun f(other: Hides) { other.one§member(); LIMIT§limit }
  companion object { private const val LIMIT§limit = 1 } }
fun Hides.one§extension() {}
fun Hides.two() = one§extension()
class Other { fun f(hides: Hides) { hides.one§extension() } }
open class Base { private fun three§base() {}; fun f() { three§base() } }
fun three§top() {}
class Derived : Base() { fun g() { three§top() } }",
        ),
    ]);
}

#[test]
fn a_package_and_its_subclasses_keep_things_to_themselves() {
    let base = "package lib;
public class Base§base {
  void near§near(int a) {} public void near§far(long a) {}
  protected void part§part(int a) {} public void part§all(long a) {}
  protected static void tool§tool(int a) {} public static void tool§tools(long a) {}
  protected Base§small(int a) {} public Base§big(long a) {}
  class Hidden§hidden {} protected class Shown§shown {}
}";
    let code = "package app;
class Part extends lib.Base§base {
  Part() { super§small(1); }
  void run(lib.Base§base base, Part part) {
    near§far(1); part§part(1); super.part§part(1); part.part§part(1); base.part§all(1); tool§tool(1);
    lib.Base.tool§tool(1); new lib.Base§big(1); new lib.Base§small(1) {}; Hidden§other h; Shown§shown s;
    new Object() { void f() { part§part(1); } };
  }
}
class Hidden§other {}
class Other { void run(Part part) { part.part§all(1); lib.Base.tool§tools(1); part.near§far(1); } }";
    // It is in the package again, but what it extends is not.
    let back = "package lib;
class Back extends app.Middle { void run(Base base) { near§far(1); base.near§near(1); part§part(1); } }
class Near extends Base { Near() { super(1); near§near(1); new Base§small(1); Hidden§hidden h; } }";
    let kotlin = "package lib
open class Shape { protected fun size§size(a: Int) {}; companion object { protected fun make§make() {} } }
fun Shape.size§around(a: Int) {}
class Round : Shape() { fun run(s: Shape, r: Round) { size§size(1); r.size§size(1); s.size§around(1); make§make() } }
fun run(s: Shape, b: Base) { s.size§around(1); b.part§part(1) }";
    check(&[
        ("lib/Base.java", base),
        ("app/Part.java", code),
        (
            "app/Middle.java",
            "package app; public class Middle extends lib.Base { Middle() { super(1); } }",
        ),
        ("lib/Back.java", back),
        ("lib/Shape.kt", kotlin),
    ]);
}

#[test]
fn java_knows_what_a_nearer_class_hides() {
    let base = "package lib; public class Base { public static class Part {} public int size; }";
    let near = "package lib;
public class Near extends Base { static class Part {} private int size; }";
    let code = "package app;
class Use { int size§size; static class Part§part {}
  class Inner extends lib.Near { Part§part p; int f() { return size§size; } } }";
    check(&[
        ("lib/Base.java", base),
        ("lib/Near.java", near),
        ("app/Use.java", code),
    ]);
}

#[test]
fn java_checks_what_type_parameters_extend() {
    check(&[(
        "A.java",
        "import java.util.*;
class A {
  <T extends A> void one§part(List<T> a) {} void one§all(Object a) {}
  static void two§any(Object... a) {} static <T extends A> void two§own(T... a) {}
  static <T> void box§free(T a) {} static void box§char(char a) {} static void small§char(char a) {}
  static void small§int(int a) {}
  void f(List<A> a, List<String> b, boolean is) {
    one§part(a); one§all(b); one§part(List.of(this)); one§all(List.of(\"\")); two§own(null);
    box§free(is ? null : 'c'); box§char('c'); small§char(is ? 1 : 'c'); small§int(is ? 1 : 2);
  }
}",
    )]);
}

#[test]
fn kotlin_calls_the_nearest_thing_that_fits() {
    let text = "package a
class Shape§shape(val a: Int) { fun size§own(a: String) {}; operator fun invoke(a: Int) {} }
class Outer {
  fun run§outer(a: Int, b: Int) {}
  fun size§two(a: Int, b: Int) {}
  fun code(run: (Int) -> Unit, size§value: Shape, call§call: (Int) -> Unit, text: String) {
    run§outer(1, 2)
    call§call(1)
    size§value(1)
    size§two(1, 2)
    fun size§three(a: Int, b: Int, c: Int) {}
    fun String.size§text() {}
    size§three(1, 2, 3)
    size§two(1, 2)
    Shape§shape(1).apply { size§own(\"\"); size§three(1, 2, 3) }
    text.apply { size§text() }
    text.size§text()
  }
  fun plain(text: String) { text.size§top(); with(text) { size§top() } }
}
fun String.size§top() {}";
    check(&[("a/A.kt", text)]);
}

#[test]
fn kotlin_looks_further_outside_for_a_class() {
    let text = "package a
import b.*
class Use {
  class Part(val a: Int) { class Other }
  val one = Part§top()
  val two: Part§name.Inner§inner = TODO()
  val three = Holder().Inside§inside(1)
}
class Holder { inner class Inside§inside(val a: Int) }
";
    let top = "package b
class Part§top§name { class Inner§inner }";
    check(&[("a/A.kt", text), ("b/B.kt", top)]);
}

#[test]
fn kotlin_extensions_need_something_to_extend() {
    let text = "package a
val name§top: String = \"\"
fun size§around() {}
class A {
  val String.name§inside: Int get() = 1
  fun A.size§inside(): Int = 1
  fun f(text: String, other: B) { name§top.length; text.name§inside; other.name§own; other.size§own(); size§inside() }
}
class B { val name§own = 1; fun size§own() {} }
fun f() { size§around() }";
    check(&[("a/A.kt", text)]);
}

#[test]
fn kotlin_calls_a_property_on_another_object() {
    let text = "package a
class Part { fun same§own() {} }
fun Part.both() {}
fun Any.length§any() = 1
fun Any.plus§any(other: Int) = 1
val top§top: Part.() -> Unit = {}
class Builder(val init§init: Part.(Int) -> Unit, val same: Part.() -> Unit, val both: Part.() -> Unit) {
  fun f(part: Part, text: String) {
    part.init§init(1); part.top§top(); part.same§own(); part.both§?(); part.init§?(); text.init§-(1)
    part.plus§any(1); text.plus§-(1); part.length§any(); text.length§-
  }
}
class Both { val a: (Int) -> Unit = {}; fun a(text: Part) {}; fun f(b: Both) { b.a§?(null!!) } }
fun missing(a: String) {}
class Null { fun missing§null(a: Part?) {}; class In { fun missing(a: String) {} }; fun f() { missing§null(null) } }";
    check(&[("a/A.kt", text)]);
}

#[test]
fn a_break_decides_what_is_known_behind_a_loop() {
    check(&[(
        "A.java",
        "class A { int v§field; void stop() {}
  void a(Object o) { while (!(o instanceof A v§a)) { for (;;) { break; } } v§a.stop(); }
  void b(Object o) { while (!(o instanceof A v§b)) { if (o == null) break; } v§field++; }
  void c(Object o) { q: { do { if (o == null) break q; } while (!(o instanceof A v§c)); v§c.stop(); } v§field++; }
  void d(Object o) { q: for (; !(o instanceof A v§d); ) { while (true) { break q; } } v§field++; }
  void i(Object o) { if (!(o instanceof A v§i)) { q: while (true) { while (true) { break q; } } } v§field++; }
  void e(Object o) { if (!(o instanceof A v§e)) { while (true) { stop(); } } v§e.stop(); }
  void f(Object o) { if (!(o instanceof A v§f)) { while (true) { break; } } v§field++; }
  void g(Object o) { if (!(o instanceof A v§g)) { switch (1) { case 1 -> { return; } } } v§field++; }
  void h(Object o) { if (!(o instanceof A v§h)) { q: { if (o == null) break q; return; } } v§field++; } }",
    )]);
    check(&[(
        "A.kt",
        "class A { fun stop§own() {} }
fun Any.stop§any() {}
fun next(): Any = A()
fun a() { var o = next(); while (o !is A) { o = next(); while (true) { break } }; o.stop§own() }
fun b() { var o = next(); while (o !is A) { o = next(); if (o == 1) break }; o.stop§any() }
fun c() { var o = next(); q@ while (o !is A) { while (true) { break@q } }; o.stop§any() }
fun d() { var o: Any; do { o = next() } while (o !is A); o.stop§own() }
fun e(o: Any) { if (o !is A) { while (true) { next() } }; o.stop§own() }
fun f(o: Any) { if (o !is A) { while (true) { break } }; o.stop§any() }",
    )]);
}

#[test]
fn new_forms_of_kotlin_are_read() {
    let text = "package a
class Part { fun run§run() = 1; val size§size = 1; operator fun component1() = Part() }
interface Go { fun go§go(): Int }
class By(go: Go) : Go by go { fun own§own() = go§go() }
class Static { companion { fun make§make() = Part() }; fun f() = make§make().run§run() }
class Backed { val list§list: List<Part>
    field = mutableListOf<Part>()
  fun f() = list§list.first().run§run() }
context(part: Part) val held§held: Int get() = part.run§run()
val given: context(Part) (Go) -> Unit = { it.go§go() }
fun f(part: Part, go: Go, other: Any) {
  (val size§local) = part; size§local; (val renamed = size§size) = part; val [first] = part; first.run§run()
  listOf(part).forEach { (val run) -> run; part.run§run() }
  do { val inner = part } while (inner.run§run() == 1)
  when (other) { is Part if other.size§size == 1 -> other.run§run(); is Go, -> other.go§go(); else -> By(go).own§own() }
  Static.make§make().run§run(); val by = object : Go by go { fun more§more() = go§go() }; by.more§more()
}
@Deprecated(\"\") @Suppress(\"\") private fun after§after() = after§after()";
    check(&[("a/A.kt", text)]);
}

#[test]
fn an_unknown_supertype_can_have_what_comes_after_it() {
    check(&[
        (
            "a/Known.java",
            "package a;
interface Known { void known§known(); int VALUE§value = 1; }
abstract class After extends outside.Thing implements Known {
  void own§own() {} void f() { own§own(); known§?(); int a = VALUE§?; } }
abstract class Before implements Known, outside.Thing { void f() { known§known(); int a = VALUE§value; } }",
        ),
        (
            "a/Use.kt",
            "package a
abstract class Late : outside.Thing(), Known { fun f() { known§?() } }
fun use(after: After, before: Before, late: Late) { after.known§?(); before.known§known(); late.known§?() }",
        ),
    ]);
}

#[test]
fn what_may_not_run_says_nothing_about_types() {
    check(&[(
        "A.kt",
        "open class A { fun own§a() {}; fun with(other: Any) = 1 }
class B : A() { fun own§b() {}; fun only§only() {} }
fun stop(): Nothing = throw Error()
fun f(a: A, b: Any, c: Any, d: Any, e: Any, maybe: A?) {
  val x = maybe ?: (b as A); b.own§-()
  maybe?.with(c as A); c.own§-()
  if (d !is A) maybe?.let { stop() }; d.own§-()
  if (e !is A) stop(); e.own§a()
  val g: Any = a; if (g !is B) { if (maybe == null) null else return }; g.only§-()
  a.with(maybe as A); maybe.own§a()
}",
    )]);
}

// Modifiers alone would belong to the next member, and nothing would be wrong.
#[test]
fn a_member_that_somebody_types_misleads_nobody() {
    let java = |typed: &str| {
        let parent = "package a; class Parent { int size() { return 1; } int count; Parent next() { return this; } }";
        let child = format!(
            "package a;\nclass Child extends Parent {{\n  int first() {{ return size() + count; }}\n  {typed}»\n  int last() {{ return size() + count + first(); }}\n  <T> T same(T a) {{ return a; }}\n  static class Inner {{ int inner; }}\n}}\nclass Other {{ int other(Child a) {{ return a.size(); }} }}\n"
        );
        let uses = "package a; class Use { int f(Child a, Other b) { a.next().size(); return a.size() + a.count + a.last() + b.other(a); } Child.Inner i; }";
        let kotlin = "package a\nfun use(a: Child, b: Other) { a.size(); a.count; a.last(); a.next().size(); b.other(a) }";
        check_typing(&[
            ("a/Parent.java", parent),
            ("a/Child.java", &child),
            ("a/Use.java", uses),
            ("a/Use.kt", kotlin),
        ]);
    };
    java("@Override «int size() { if (count > 1) { return 2; } return first(); }");
    java(
        "«Child next() { Parent a = super.next(); return new Child() { int size() { return 1; } }; }",
    );
    java("private static final «int count = \"a\".length();");
    java("«int next(int count, int size) { return count + size; }");
    java("«<T extends Parent> T next(T a, int... b) { return b.length > 0 ? a : null; }");
    let kotlin = |typed: &str| {
        let parent = "package a\nopen class Parent { open fun size() = 1; open val count = 1; open fun next() = this }";
        let child = format!(
            "package a\nopen class Child : Parent() {{\n  fun first() = size() + count\n  {typed}»\n  fun last() = size() + count + first()\n  class Inner {{ val inner = 1 }}\n}}\nclass Other {{ fun other(a: Child) = a.size() }}\n"
        );
        let uses = "package a\nfun use(a: Child, b: Other, c: Child.Inner) { a.next().size(); a.size() + a.count + a.last(); b.other(a) }";
        let java = "package a; class Use { void f(Child a, Other b) { a.size(); a.getCount(); a.last(); b.other(a); } }";
        check_typing(&[
            ("a/Parent.kt", parent),
            ("a/Child.kt", &child),
            ("a/Use.kt", uses),
            ("a/Use.java", java),
        ]);
    };
    kotlin("override «fun size(): Int { if (count > 1) { return 2 }; return first() }");
    kotlin("override «fun size() = when (count) { 1 -> \"${first()}\".length; else -> 2 }");
    kotlin("override «val count: Int get() = first()");
    kotlin("override «val count by lazy { listOf(1).map { it + 1 }.first() }");
    kotlin("«fun next(count: Int, size: Int): Int { return count + size }");
    kotlin("override «fun next(): Child = object : Child() { override fun size() = 1 }");
}

#[test]
fn a_library_calls_a_lambda_for_its_own_objects() {
    check(&[(
        "A.kt",
        "import outside.launch
import outside.mock
class Store { fun load§store() = 1; val size§size = 1 }
class First(val store§first: Store) {
  fun load§own() = 1
  fun f() = launch { store§first.load§store(); load§own(); launch(1) { load§own() }; launch { load§own() } }
  fun g() { val a: Store = mock { load§?() }; val b = launch { load§own() }; take(mock { load§?() })
    mock<Store> { load§?() }; launch(store§first) { load§?() }; store§first.apply { mock { load§store() } }; launch(1) with { load§?() } }
  fun take(store: Store) {}
}
class Second(val store§second: Store) { fun f() { launch { store§second.size§size } } }",
    )]);
}

#[test]
fn java_and_kotlin_use_each_other() {
    check(&[
        (
            "src/main/java/j/Bean.java",
            "package j;
public class Bean§bean { private int size;
  public int getSize§getsize() { return size; } public void setSize§setsize(int size) {}
  public boolean isOpen§isopen() { return true; } public static Bean§bean make§make() { return null; }
  public void on§on(Listener§listener a) {} public interface Listener§listener { void heard§heard(Bean a); }
  void kotlin() { new k.User§user(\"\").getName§name(); k.UserKt.greet§greet(null); k.User.Companion.of§of();
    k.User.fast§fast(); k.Single.INSTANCE.hi§hi(); k.Tools.other§other(); k.User.LIMIT§limit++; } }",
        ),
        (
            "src/main/kotlin/k/User.kt",
            "package k
import j.Bean§bean
class User§user(val name§name: String) : Bean() {
  companion object { fun of§of() = User(\"\"); @JvmStatic fun fast§fast() {}; const val LIMIT§limit = 1 }
  fun test() { size; isOpen§isopen; Bean.make§make().size§getsize; on§on { it.isOpen§isopen } } }
fun User.greet§greet() = name§name
object Single { fun hi§hi() {} }",
        ),
        (
            "src/main/kotlin/k/Tools.kt",
            "@file:JvmName(\"Tools\")
package k
@JvmName(\"other\") fun some§other() {}",
        ),
    ]);
}

#[test]
fn common_code_means_what_is_expected() {
    check(&[
        (
            "src/commonMain/kotlin/p/File.kt",
            "package p
expect class File§file { fun read§read(): String }
expect fun open§open(): File§file
fun use() = open§open().read§read()",
        ),
        (
            "src/jvmMain/kotlin/p/File.jvm.kt",
            "package p
actual class File { actual fun read() = \"\"; fun more§more() {} }
actual fun open() = File()
fun platform() { File().more§more() }",
        ),
    ]);
}

#[test]
fn a_platform_does_not_get_what_another_one_has() {
    let common = "package p
expect class File§file { fun read§read(): String; companion object { fun open§open(): File } }";
    let native = "package p
actual class File { actual fun read() = \"\"; actual companion object { actual fun open() = File() } }";
    // Somebody has yet to write the companion.
    let jvm = "package p
actual class File§file { actual fun read§read() = \"\" }";
    let test = "package p; class Test { void run(File§file file) { file.read§read(); File.Companion.open§open(); } }";
    check(&[
        ("src/commonMain/kotlin/p/File.kt", common),
        ("src/nonAppleMain/kotlin/p/File.kt", native),
        ("src/jvmMain/kotlin/p/File.kt", jvm),
        ("src/jvmTest/java/p/Test.java", test),
    ]);
}

#[test]
fn what_a_file_that_cannot_be_read_could_declare_is_open() {
    let use_it = "package a; class Use { Shape§? s; Other§other o; Other§other.Part§? p; class In { class Part {} }
  void f() { o.more§?(); o.size§size(); } }";
    let other = "package a; class Other§other extends Shape { void grow() {} void size§size() {} }";
    let broken = "package a; class Shape { void grow() {} void more() { ";
    check_unfinished(
        &[
            ("a/Use.java", use_it),
            ("a/Other.java", other),
            ("a/Shape.java", broken),
        ],
        1,
    );
}

#[test]
fn a_file_that_nobody_can_read_only_matters_to_its_package() {
    let near = "package a; import b.*;
class Near { Big§? big; Known§known known; Far§? far; void f() { known.run§run(); big.run§?(); } }";
    let far = "package c; import a.Known; import b.*;
class Use { Known§known known; Far§far far; void f() { known.run§run(); far.run§far(); String.valueOf§-(1); } }";
    let kotlin = "package c
import a.Known
import b.Far
import a.help§?
fun use(known: Known§known, far: Far§far) { known.run§run(); far.run§far(); help§?(); near§near() }
fun near§near() {}
class Other { fun help() {} }";
    check_unfinished(
        &[
            ("src/main/java/a/Big.java", UNREADABLE),
            ("src/main/java/a/Near.java", near),
            (
                "src/main/java/a/Known.java",
                "package a; public class Known§known { public void run§run() {} }",
            ),
            (
                "src/main/java/b/Far.java",
                "package b; public class Far§far { public void run§far() {} }",
            ),
            ("src/main/java/c/Use.java", far),
            ("src/main/kotlin/c/Use.kt", kotlin),
            ("src/main/kotlin/a/help.kt", UNREADABLE),
        ],
        2,
    );
}

#[test]
fn more_functions_than_are_told_apart_are_open() {
    let same = (0..500).map(|number| format!("  void many(C{number} a) {{}}\n"));
    let same = same.collect::<String>();
    let text = format!(
        "class A {{\n{same}  void f(A a, C1 b) {{ many§?(b); a.many§?(b); g§g(); }} void g§g() {{}}\n}}"
    );
    check_unfinished(&[("A.java", &text)], 1);
}

#[test]
fn an_extension_for_null_comes_before_members_that_need_an_object() {
    let text = "package p
class Box§Box { val size§size = 2; fun m§m() = 1; fun find§find(): Box? = null }
fun Box§Box?.m§n(): String = \"\"
fun known(a§a: Box§Box, b§b: Box?) {
  a.m§m(); a.find().m§?(); a.find()!!.m§m(); a.find()?.m§m(); Box().m§m()
  b.m§?(); b?.m§m()
  if (b§b != null) b.m§m()
  b.run { m§?() }; b?.run { m§m() }; a.run { m§m() }
  val c = b ?: return
  c.m§m(); b.m§m()
}
fun Box?.isThere() = size§?
fun Box?.count(): Int { if (this == null) return size§?; return size§size }
fun reference() { val a = Box§Box?::m§?; val b = Box§Box::m§m }
class Taker {
  fun take§take(a: Box) {}
  fun take§more(a: Box?, times: Int = 1) {}
  fun all(a: Box, b: Box?) { take§take(a); take§?(b); take§more(b, 2) }
}
val size = 1";
    check(&[("src/A.kt", text)]);
}

#[test]
fn a_value_of_two_types_has_the_methods_of_both() {
    let text = "package p
interface One { fun m§one(a: List<Low>): Int }
interface Low : One
interface Two { fun m§two(a: List<One>): Int }
fun f(a: One, low: List<Low>, all: List<One>) {
  if (a is Two) { a.m§one(low); a.m§two(all) }
}";
    check(&[("src/A.kt", text)]);
}

#[test]
fn a_reference_means_the_nearest_thing_with_the_wanted_type() {
    let text = "package p
import q.*
import q.imported
fun first§top(a: Int) = 1
fun pick§number(a: Int) = 1
fun pick§text(a: String) = \"\"
fun takes(f: (Int) -> Any) {}
class C§C(val x§x: Int) {
  constructor§made(a: String) : this(1)
  fun first§member(a: String) = 1
  fun m§m(a: Int) = 1
  class Nested { fun f() { takes(::first§top); takes(::m§?) } }
  companion object { fun shared§shared(a: Int) = 1 }
  fun f() {
    fun pick§local() = 1
    takes(::first§top); takes(::pick§number); takes(::shared§shared); takes(::m§m)
    listOf(\"\").map(::first§member); listOf(\"\").map(::pick§text); listOf(\"\").map(::C§made)
    this::m§m; C::x§x; C§C.Companion::shared§shared; ::imported§imported; ::first§member
  }
}
fun use(c: C, all: List<C>) {
  all.map(C::x§x).map(::pick§number); all.map(C::later§extension); c::later§extension
  takes(c::m§m); val f: (C, Int) -> Int = C::m§m; Thing§object::go§go
}
fun C.later§extension() = 1";
    let other = "package q
fun imported§imported() = 1
object Thing§object { fun go§go() = 1 }";
    check(&[("src/A.kt", text), ("src/B.kt", other)]);
}

#[test]
fn a_reference_can_make_an_object() {
    let text = "package p
class Out§Out {
  class Nest§nest(val x§x: Int) { constructor§made(a: String) : this(1) }
  inner class In§In { val y§y = 1 }
  enum class Top { ONE; fun f() { 1.let(::Top§top) } }
}
class Top§top(val number: Int)
fun f(out: Out) {
  1.let(Out§Out::Nest§nest).x§x; \"\".let(Out::Nest§made).x§x
  out.let(Out::In§In).y§y; run(out::In§In).y§y
}
class One : Kind { val it§one: One = this }
interface Kind
val Kind.it§two: Two get() = TODO()
class Two : Kind
val nearest: (One) -> Kind = One::it§one
val wanted: (One) -> Two = One::it§two";
    check(&[("src/A.kt", text)]);
}

#[test]
fn java_is_read_that_the_grammar_does_not_know() {
    let shape = "package p;
sealed interface Shape§shape permits Shape§shape.Dot§dot, Shape§shape.Line§line {
  record Dot§dot(int x§x) implements Shape§shape {}
  record Line§line(Dot§dot a, Dot§dot b) implements Shape§shape {}
}";
    let text = "package p;
import module java.base;
class Base { Base§base(int a) {} }
class A extends Base {
  double number = 00d + 09f + 1__0; String text = \"\"\"
    ///\"\"\";
  final int own§own;
  A§int(int a§a) {
    if (a§a < 0) throw new IllegalArgumentException();
    this.own§own = a§a; // It is checked now.
    super§base(check§check(a§a));
  }
  A() { int b§b = 1; this§int(b§b); }
  static int check§check(int a) { return a; }
  static void many§many(String a, Object @Deprecated @SafeVarargs ... b) {}
  int f§f(Shape§shape s) {
    if (s instanceof Shape§shape.Line§line(Shape§shape.Dot§dot(int c§c), @Deprecated Shape§shape.Dot§dot b§d) && c§c > 0) { return b§d.x§x(); }
    many§many(\"\", s);
    return switch (s) {
      case Shape§shape.Line§line(Shape§shape.Dot§dot(var c§e), final var y§y) when c§e > y§y.x§x() -> c§e;
      case Shape§shape.Dot§dot _, Shape§shape.Line§line _ -> check§check(1);
    };
  }
}";
    check(&[("src/p/Shape.java", shape), ("src/p/A.java", text)]);
}

#[test]
fn rare_forms_of_kotlin_are_read() {
    let text = "@file : Suppress (\"unused\")
package p
annotation class Nls
class Theme(val alpha§alpha: Float) { fun of§of(alpha: Float = .5f, other: Double = .25) = Theme(alpha) }
fun @Nls String.title§title() = this
fun take§take(name: String, on: (Int) -> Int): Int = on(1)
fun make§make(on: () -> Unit) = on()
class Handler(val handler: suspend context(Theme) String.(Int) -> Theme)
sealed interface Sort { object One§one : Sort; class Two§two(val open§open: Int) : Sort }
fun f(values: List<Theme>, data§data: Map<String, Theme>, sort: Sort): Int {
  for (value§value in values) { value§value.of§of(.5f) }
  for (override§over in data§data.values) override§over.of§of(other = .75)
  for ((data§key, open§theme) in data§data) open§theme.of§of(alpha = 1f)
  val [first§first, second] = \"\" to 1
  val alphaOf§next: (Theme) -> Float = if (values.isEmpty()) { theme§a -> theme§a.alpha§alpha } else { it§b -> it§b.alpha§alpha }
  when (sort) {
    is Sort.Two§two -> if (sort.open§open > 1) return sort.open§open
    else -> alphaOf§next(values.first())
  }
  first§first.title§title()
  make§make @Nls { take§take(\"\") { it } }
  return take§take(\"a\")
  { value§c -> value§c + 1 }
}";
    check(&[("src/A.kt", &format!("\u{feff}{text}"))]);
}

#[test]
fn an_enum_has_more_than_it_declares() {
    let text = "package p
enum class Kind { ONE; fun own§own() = name§-; val number get() = ordinal§- }
class Other { val name§name = 1; val ordinal = 1; val entries = 1; fun values() = 1; fun valueOf(a: String) = 1 }
fun f(k: Kind, o: Other) {
  k.name§-; k.ordinal§-; Kind.ONE.name§-; o.name§name
  Kind.valueOf§-(\"\").own§own(); Kind.values§-()[0].own§own(); Kind.entries§-.first().own§own()
}";
    check(&[("src/A.kt", text)]);
}

#[test]
fn something_unknown_among_the_arguments_leaves_the_result_open() {
    let kotlin = "package p
import java.io.Closeable
import x.y.other
class Own : Closeable { override fun close§close() {} }
fun f(a: Own, all: List<Own>) {
  listOf(a, a).forEach { it.close§close() }; listOf(a, other()).forEach { it.close§?() }
  listOf<Own>(other()).forEach { it.close§close() }
  all.fold(a) { last, _ -> last }.close§close(); all.fold(a) { _, _ -> other() }.close§?()
  all.reduce { one, _ -> one.close§close(); one }.close§close()
}";
    let java = "package p;
import java.util.List;
import x.y.Other;
class Use {
  void f(Own a) { List.of(a, a).get(0).close§close(); List.of(a, Other.make()).get(0).close§?(); }
}";
    check(&[("src/p/A.kt", kotlin), ("src/p/Use.java", java)]);
}

#[test]
fn null_needs_a_parameter_that_takes_it() {
    let text = "package p
class Out { class Nest }
class Near { fun m§near(a: Out.Nest) = 1; fun n§n(a: Out.Nest?) = 1 }
class Far {
  fun m§far(a: Near?) = 1
  fun n(a: Near?) = 1
  fun f(near: Near) { with(near) { m§far(null); n§n(null); m§near(Out.Nest()) } }
}";
    check(&[("src/A.kt", text)]);
}

#[test]
fn classes_in_an_object_can_use_what_it_has() {
    let text = "package p
object Tools§Tools {
  val size§own = 1
  fun act§act() = 1
  class In { fun f() { size§own; act§act() } }
  interface Way { fun g() = size§own }
}
class Box {
  val size§box = 1
  companion object { val most§most = 1; class Deep { fun f() = most§most + size§top } }
  inner class Part { fun f() = size§box }
}
val size§top = 1
val most = 2
fun act() = 2";
    check(&[("src/A.kt", text)]);
}

#[test]
fn an_unknown_type_argument_can_be_anything() {
    let java = "package p;
import java.util.*;
class Use {
  void a§all(List<?> a) {} void a§any(Object a) {}
  void b§first(Set<Object> a) {} void b§second(Object a) {}
  void f(List<String> texts, List<?> some, Set<?> set, Box<?> box) {
    a§all(texts); a§all(some); a§any(set); b§?(set);
    box.get().run§run();
  }
}
class Sub extends Missing { void c§c(Box<?> a) {} void f(Box<?> box) { c§c(box); } }
class Box<T extends Job> { T get() { return null; } }
class Job { void run§run() {} }";
    let kotlin = "package p
class Item { fun use§use() = 1 }
fun f(all: Collection<Item>, any: Any) {
  if (all is List<*>) { all[0].use§use(); for (one in all) one.use§use() }
  if (any is Box<*>) any.get().run§run()
}";
    check(&[("src/p/Use.java", java), ("src/p/B.kt", kotlin)]);
}

#[test]
fn a_library_hides_nothing_that_is_imported_by_its_name() {
    let test = "package t;
import static p.Tools.help§help;
import static p.Tools.*;
import x.y.Case;
class Test extends Case { void f() { help§help(); other§?(); } }
class Second extends Third { void f() { help§?(); } }
class Third extends Unclear {}
class Unclear { void help() {} }
class Unclear { }";
    let tools = "package p;
public class Tools { public static void help§help() {} public static void other() {} }";
    check(&[("src/t/Test.java", test), ("src/p/Tools.java", tools)]);
}

#[test]
fn a_module_uses_the_nearest_copy_of_a_class() {
    let text = "package p; public class Box { public void go() {} }";
    let marked = "package p; public class Box§Box { public void go§go() {} }";
    let test = "package p; class BoxTest { void f(Box§Box a) { a.go§go(); } }";
    check(&[
        ("box/src/main/java/p/Box.java", marked),
        ("old/box/src/main/java/p/Box.java", text),
        ("tests/src/test/java/p/BoxTest.java", test),
    ]);
}

#[test]
fn a_local_class_knows_its_name_from_its_first_line_on() {
    let java = "class A { void f() {
  class Local§Local implements Comparable<Local§Local> { public int compareTo(Local§Local a) { return a.x§x; } int x§x; }
} }";
    let kotlin = "fun f() { class Own§Own(val x§x: Int) : Comparable<Own§Own> { override fun compareTo(other: Own§Own) = other.x§x } }";
    check(&[("A.java", java), ("B.kt", kotlin)]);
}

#[test]
fn a_file_can_have_zeros_in_text() {
    let java = "class A { String a§a = \"\0\"; char b = '\0'; String c = a§a; }";
    let kotlin = "class B { val a§b = \"\0 ${1}\"; val c = a§b /* \0 */ }";
    check(&[("A.java", java), ("B.kt", kotlin)]);
}

#[test]
fn a_lambda_with_types_says_what_a_function_works_on() {
    let text = "import java.util.function.*;
class A {
  static class Base { void m§base() {} }
  static class Low extends Base { void m§low() {} }
  static <T> void use(Supplier<T> make, Consumer<T> first, Consumer<T> then) {}
  void f() {
    use(() -> new Low(), a -> a.m§base(), (Base a) -> a.m§base());
    use(() -> new Low(), a -> a.m§low(), a -> a.m§low());
  }
}";
    check(&[("A.java", text)]);
}

#[test]
fn a_function_can_extend_the_companion_of_a_library_class() {
    let text = "package p
val String.Companion.NONE§text get() = \"\"
val Int.Companion.NONE§number get() = 0
fun String.Companion.make§make(a: Int) = \"\"
fun Int.Companion.make§made(a: Int) = 1
fun f() { String.NONE§text; Int.NONE§number; String.make§make(1); Int.make§made(1); Int.MAX_VALUE§- }";
    check(&[("src/A.kt", text)]);
}

#[test]
fn a_platform_adds_classes_behind_those_that_the_code_writes_first() {
    let common = "package p
expect interface Sink { fun close§close() }
expect interface Buffered : Sink { fun b() }
fun f(b: Buffered) { b.close§close() }";
    let jvm = "package p
import java.nio.channels.WritableByteChannel
actual interface Sink : java.io.Closeable { actual override fun close§close() }
actual interface Buffered : Sink, WritableByteChannel { actual fun b() }
interface Other : WritableByteChannel, Sink
fun g(b: Buffered, c: Other) { b.close§close(); c.close§-() }";
    let native = "package p
actual interface Sink { actual fun close() }
actual interface Buffered : Sink { actual fun b() }";
    check(&[
        ("src/commonMain/kotlin/A.kt", common),
        ("src/jvmMain/kotlin/A.kt", jvm),
        ("src/nativeMain/kotlin/A.kt", native),
    ]);
}

#[test]
fn numbers_and_their_arrays_have_types() {
    let text = "package p
fun Int.a§int() {}; fun Long.a§long() {}; fun UInt.a§uint() {}; fun ULong.a§ulong() {}
fun ByteArray.a§bytes() {}; fun LongArray.a§longs() {}
fun of§small(a: UByte) {}; fun of§text(a: String) {}
fun f() {
  5u.a§uint(); 5uL.a§ulong(); 4294967295u.a§uint(); 4294967296u.a§ulong(); 0xFFu.a§uint(); 0b1uL.a§ulong()
  2147483647.a§int(); 2147483648.a§long(); 0x7FFF_FFFF.a§int(); 0xFFFF_FFFF.a§long(); of§small(5u)
  val longs = LongArray(3); longs.a§longs(); longs[0].a§long(); (longs[0] xor longs[1]).a§long()
  ByteArray(3) { 1 }.a§bytes()
  Integer.MAX_VALUE.a§int(); Integer.parseInt(\"5\").a§int(); java.lang.Long.MAX_VALUE.a§long()
}";
    check(&[("src/A.kt", text)]);
}

#[test]
fn a_function_comes_before_a_value_that_can_be_null() {
    let text = "package p
class Act { operator fun invoke(a: Int) {} }
val Any.size: Int get() = 1
fun a(b: Int, a: Act?) { a§?(1) }
fun b(b§value: Act) { b§value(1) }
class C(val size§own: Int) {
  fun <T> T.any() { size§? }
  fun <T : Any> T.some() { size§ext }
}
val Any.size§ext: Int get() = 1";
    check(&[(
        "src/A.kt",
        &text.replacen("val Any.size: Int get() = 1\n", "", 1),
    )]);
}

#[test]
fn a_reference_skips_what_does_not_fit() {
    let one = "package p
import q.Made
class Made§own { }
class Outer { class Made(val a: Int, val b: Int); fun f() { use(::Made§own); either(::Made§?); val a = ::Made } }
fun use(a: () -> Any) {}
fun either(a: () -> Any) {}
fun <R> either(a: (Int, Int) -> R) {}
fun <T, R> T.with(a: T.() -> R) {}
fun <R> some(vararg a: R) {}
class C { fun some() {}; fun f() { with(::some§?) } }";
    let two = "package q
class Made(val a: String, val b: Int)";
    check(&[("src/p/A.kt", one), ("src/q/B.kt", two)]);
}

#[test]
fn kotlin_sees_no_static_fields_in_an_object() {
    let above = "package p; public class Above { public Object d§above; public static int only; }";
    let below = "package p; public class Below extends Above { public static Integer d§below; }";
    let text = "package p
fun f(a: Below) { a.d§above; Below.d§below }";
    check(&[
        ("src/main/java/p/Above.java", above),
        ("src/main/java/p/Below.java", below),
        ("src/main/kotlin/p/A.kt", text),
    ]);
}

#[test]
fn methods_for_different_types_do_not_override_each_other() {
    let text = "package p
open class Base { fun <T : Number> of§number(a: T, b: List<T>) {}; open fun <T> all§all(a: T) {} }
class Low : Base() {
  fun <T> of§any(a: T, b: List<T>) {}
  override fun <T> all§low(a: T) {}
  fun f() { of§number(1, listOf(1)); of§any(\"\", listOf(\"\")); all§low(1) }
}";
    check(&[("src/A.kt", text)]);
}

#[test]
fn a_reference_can_be_to_an_extension_of_an_object_around_it() {
    let text = "package p
class C {
  fun f() { use(::more§c); use(::only§top) }
}
class D
fun C.more§c(): Int = 1
fun D.more§d(): Int = 1
fun only§top(): Int = 1
fun D.only§only(): Int = 1
fun use(a: () -> Int) {}
fun D.g() { use(::more§d); use(::only§only) }";
    check(&[("src/A.kt", text)]);
}

#[test]
fn an_override_has_the_default_values_from_above() {
    let text = "package p
import lib.Lib
open class Base { open fun go§base(a: Int = 1) {}; open fun of(a: Int) {} }
class Low : Base() {
  override fun go§low(a: Int) {}
  override fun of§low2(a: Int) {}
  fun f() { go§low(); go§low(1); of§none() }
}
class Far : Lib() {
  override fun go(a: Int) {}
  fun f() { go§?() }
}
fun go() {}
fun of§none() {}";
    check(&[("src/A.kt", text)]);
}

#[test]
fn a_class_needs_as_many_type_arguments_as_it_declares() {
    let text = "package p
class Two§two<A, B>(val a: Any)
fun <A> Two§one(a: Any): Int = 1
fun f() { Two§two<Int, Int>(1); Two§one<Int>(1) }";
    check(&[("src/A.kt", text)]);
}

#[test]
fn a_companion_shares_only_the_classes_that_it_declares() {
    let text = "package p
class In§top
open class Base { class In }
class C { companion object : Base() { class Own§own }; val a: In§top = In§top(); val b: Own§own? = null }";
    check(&[("src/A.kt", text)]);
}

#[test]
fn an_extension_has_to_agree_with_the_type_it_is_called_on() {
    let text = "package p
open class M; class N : M()
class Box<T>
fun <T : M> Box<T>.map§box(a: List<T>): Int = map§?(listOf(M()))
fun <R> map(a: R): Int = 1
fun <T> Box<T>.put§one(a: T) {}
fun <T> Box<T>.put§all(a: List<T>) {}
fun put(a: Any) {}
fun <T> Box<T>.each(a: List<T>, b: Any) { for (one in a) { put§one(one) }; put§all(a); put§?(b) }
fun Box<M>.f() { put§one(N()); put§all(listOf(N())); map§box(listOf(N())) }";
    check(&[("src/A.kt", text)]);
}

#[test]
fn a_function_that_needs_a_context_is_called_only_with_one() {
    let text = "package p
class Log { fun String.put§member() {} }
class Net
context(net: Net) fun String.put§net() {}
context(log: Log) fun String.save() = with(log) { put§member() }
context(net: Net) fun String.send() { put§net() }
fun go§log(a: context(Log) () -> Unit) {}
fun Log.run§first(a: Log.() -> Unit, b: Int) {}
context(log: Log) fun run§second(a: context(Log) () -> Unit) = log.run§first(a, 1)
fun context§none() {}
fun f() { go§log { \"\".save() } }";
    check(&[("src/A.kt", text)]);
}

#[test]
fn the_types_that_a_lambda_writes_choose_a_function() {
    let text = "package p
open class Bad; class Worse : Bad()
fun <A> safe§any(or: (Bad) -> A) {}
fun <T : Bad, A> safe§one(or: (T) -> A) { safe§any { a: Bad -> a }; safe§any { a -> a }; safe§any { it } }
fun f(bad: (Bad) -> Int, text: (String) -> Int) {
  safe§one { a: Worse -> a }; safe§any { a: Bad -> a }; take§bad(bad); take§text(text)
}
fun take§bad(a: (Bad) -> Int) {}
fun take§text(a: (String) -> Int) {}
abstract class Many§many<C : Collection<T>, T>(a: Int)
class Set§set<T>
class Few<T> : Many§many<Set§set<T>, T>(1)";
    check(&[("src/A.kt", text)]);
}

#[test]
fn a_value_of_one_of_two_types_has_what_both_have() {
    let text = "package p
interface Named { val name§name: Int }
sealed class Base { open val kind§base = 1 }
sealed class Mid : Base() { override val kind§mid = 2 }
class A : Mid(), Named { override val name = 1 }
class B : Mid(), Named { override val name = 2 }
class C : Base()
fun f(x: Any, b: Base) {
  if (x is A || x is B && x.hashCode() == 1) { x.kind§mid; x.name§name }
  if (b is A || b is C) b.kind§base
  when (b) { is A, is B -> { b.kind§mid; b.name§name } is C, is Named -> b.kind§base; else -> {} }
  if (b !is A && b !is B) return
  b.kind§mid
}";
    check(&[("src/A.kt", text)]);
}

#[test]
fn a_member_that_is_not_there_is_open() {
    let text = "package p
import lib.has
import lib.make
class Tools { fun String.fix§fix() {}; fun String.has() {} }
class Box { val size = 1 }
class Own§own
fun tools(a: Tools.() -> Unit) {}
fun lib.Lib.tools(a: Tools.() -> Unit) {}
fun f(own: Own§own) { own.size§?; own.f§?(); own.has§-(); make().tools { \"\".fix§?() }; \"\".fix§-() }";
    check(&[("src/A.kt", text)]);
}

#[test]
fn only_names_that_no_library_has_can_be_guessed() {
    let can_guess = |name: &str| {
        let guess = Guess {
            symbol: &format!("frigg jvm . . p/A#{name}()."),
            name,
            before: "a.",
            written: name,
            after: "()",
        };
        Jvm.can_guess(&guess)
    };
    assert!(can_guess("toNonEmptyListOrNull"));
    assert!(
        !["toMap", "writeInt", "assertThat"]
            .into_iter()
            .any(can_guess)
    );
}

#[test]
fn what_extends_a_class_or_its_companion_comes_before_the_next_companion() {
    let text = "package p
interface Face { companion object { fun make() = 1 } }
fun make§top() = 1
open class Base { companion object { fun low§low() = 1; val both = 1 } }
class A : Base(), Face {
  companion object { fun own() = 1; fun kept§kept() = 1 }
  fun f() { own§own(); both§both; low§low(); kept§kept(); make§top() }
  class In { fun f() { both§both; low§low() } }
}
fun A.own§own() = 1
val A.Companion.both§both get() = 1
interface Up { companion object { fun of() = 1 } }
interface Low : Up { companion object }
fun Low.Companion.of§of() = 1
fun f() { Low.of§of(); A.both§both }";
    check(&[("src/A.kt", text)]);
}

#[test]
fn an_override_is_as_visible_as_what_it_overrides() {
    let text = "package p
open class Sup {
  protected open fun get§sup() = 1
  protected open val v = 1
  fun f(low: Low, mid: Mid) { low.get§any(); mid.get§sup(); low.v§any2; low.of§low() }
  protected open fun of() = 1
}
open class Mid : Sup()
class Low : Mid() {
  override fun get§own() = 2
  override val v = 2
  public override fun of§low() = 2
  fun g(other: Low) { other.get§own(); get§own() }
}
fun Any.get§any() = 1
val Any.v§any2 get() = 1
fun g(low: Low) { low.get§any(); low.of§low() }";
    check(&[("src/A.kt", text)]);
}

#[test]
fn a_reference_can_be_to_what_a_companion_has() {
    let text = "package p
class A(val x: Int) {
  fun go§own() = 1
  companion object { fun of§of() = 1; fun go() = \"\"; val v§v = 1 }
}
fun A.ext§ext() = 1
fun A.Companion.ext() = \"\"
fun A.Companion.more§more() = 1
fun none(a: () -> Int) {}
fun one(a: (A) -> Int) {}
fun f() { none(A::of§of); one(A::go§own); none(A::v§v); one(A::ext§ext); none(A::more§more) }";
    check(&[("src/A.kt", text)]);
}

#[test]
fn a_companion_comes_before_static_members_from_java() {
    let java = "package p;
public class J { public static int b§java = 1; public static int go§javaGo() { return 1; } }";
    let kotlin = "package p
open class C : J() {
  companion object { val b§own = \"\"; fun go§ownGo() = \"\" }
  fun f() { b§own; go§ownGo() }
}
class D : J() { fun f() { b§java; go§javaGo() } }
fun f() { C.b§own; C.go§ownGo(); C::go§ownGo; J.b§java; J.go§javaGo() }";
    check(&[("src/J.java", java), ("src/C.kt", kotlin)]);
}

#[test]
fn only_getters_from_java_are_properties() {
    let java = "package p;
public class J {
  public void getB() {}
  public int getC§c() { return 1; }
  public void setD(int d) {}
  public static int getE() { return 1; }
}";
    let kotlin = "package p
interface I { fun getZ(): Int }
class K : J(), I { override fun getB() {}; override fun getC§own() = 2; override fun getZ() = 1 }
val Any.b§b get() = 1
val Any.c get() = 1
var Any.d§d: Int get() = 1; set(value) {}
val Any.e§e get() = 1
val Any.z§z get() = 1
fun f(j: J, k: K) { j.b§b; j.c§c; j.d§d; j.d§d = 1; j.e§e; k.b§b; k.c§own; k.z§z }";
    check(&[("src/J.java", java), ("src/K.kt", kotlin)]);
}

#[test]
fn a_reference_makes_no_object_from_a_function() {
    let java = "package p;
public class J { public int h(Runnable r) { return 1; } }";
    let kotlin = "package p
fun h§top(a: Any) = 1
fun use(a: (() -> Int) -> Unit) {}
class K : J() { fun f() { use(::h§top) } }";
    check(&[("src/J.java", java), ("src/K.kt", kotlin)]);
}

#[test]
fn code_in_an_open_comment_can_still_declare_something() {
    let near = "package p /* never closed
class Tool";
    let far = "package p
class Tool";
    let user = "package p
fun f() = Tool§?()";
    let files = [
        ("a/src/main/kotlin/Tool.kt", near),
        ("b/src/main/kotlin/Tool.kt", far),
        ("a/src/main/kotlin/User.kt", user),
    ];
    check_unfinished(&files, 1);
}

#[test]
fn an_assertion_says_what_a_value_is() {
    let text = "package p
import kotlin.test.*
open class A { open fun go§a() = 1 }
class B : A() { override fun go§b() = 2 }
class C(val a: A) {
  fun one() { a.go§a(); assertIs<B>(a); a.go§b() }
  fun two() { assertFalse(a !is B); a.go§b() }
  fun three() { assertTrue(a is B); a.go§b() }
}";
    // This one is written in Java, and promises nothing.
    let other = "package q
import org.junit.Assert.assertTrue
import p.*
class D(val a: A) { fun three() { assertTrue(a is B); a.go§a() } }";
    check(&[("src/A.kt", text), ("src/D.kt", other)]);
}

#[test]
fn a_test_of_coroutines_knows_what_is_around_it() {
    let text = "package p
import kotlinx.coroutines.test.*
class T(val size§size: Int, val currentTime§time: Int, val scope§scope: TestScope) {
  fun one() = runTest { size§size; currentTime§-; testScheduler§-.runCurrent§-() }
  fun two() = scope§scope.runTest { size§size; this@T.currentTime§time }
}
fun other(size: Int, scope: Int, a: () -> Unit) {}";
    check(&[("src/T.kt", text)]);
}

#[test]
fn a_class_above_that_somebody_types_can_have_what_fits_better() {
    let files = [
        (
            "src/Top.java",
            "package p; class Top { void d(boolean[] c) {} }",
        ),
        (
            "src/Mid.java",
            "package p; class Mid extends Top { void d§mid(Object c) {} }",
        ),
        (
            "src/Low.java",
            "package p; class Low extends Mid { void f(boolean[] c, Object o) { d§?(c); d§mid(o); } }",
        ),
        ("src/Half.java", "package p; class Half { void f() { Top"),
    ];
    check_unfinished(&files, 1);
}

#[test]
fn static_members_from_java_come_after_extensions_and_only_in_the_class() {
    let java = "package q;
public class J {
  public static int st§javaSt; public static int m§javaM(int x) { return 1; }
  public static int left§left; public int own§own;
}";
    let kotlin = "package p
import q.J
val Q.st§st: String get() = \"\"
fun Q.m§m(x: Int): String = \"\"
val left§top: Long = 1
class Q : J() {
  fun t() { st§st; m§m(1); left§left; own§own }
  companion object { fun c() { st§javaSt; m§javaM(1); left§left } }
}
fun J.f() { left§top; own§own }";
    check(&[("src/J.java", java), ("src/Q.kt", kotlin)]);
}

#[test]
fn a_property_wins_over_a_getter_and_a_field_over_a_property() {
    let java = "package p;
public class J {
  public String getSize() { return null; }
  public String getOther§other() { return null; }
  public String field§field;
}";
    let kotlin = "package p
class K : J() {
  val size§size: Int = 1
  override fun getOther§own(): String = \"\"
  fun t() { size§size; other§own }
}
fun t() { K().size§size; K().other§own; J().other§other; K().field§field }";
    check(&[("src/J.java", java), ("src/K.kt", kotlin)]);
}

#[test]
fn the_first_of_two_types_counts_if_no_result_is_closer() {
    let text = "package p
interface A { fun same§a(): String; fun up§aUp(): CharSequence; fun down§aDown(): String }
interface B { fun same§b(): String; fun up§bUp(): String; fun down§bDown(): CharSequence }
abstract class C { abstract fun same§c(): String }
fun ab(x: A) { if (x is B) { x.same§b(); x.up§bUp(); x.down§aDown() } }
fun ba(x: B) { if (x is A) { x.same§a(); x.up§bUp(); x.down§aDown() } }
fun both(x: Any) { if (x is B && x is A) { x.same§b() } }
fun ac(x: A) { if (x is C) { x.same§c() } }
fun ca(x: C) { if (x is A) { x.same§a() } }";
    check(&[("src/A.kt", text)]);
}

#[test]
fn what_java_keeps_in_a_package_depends_on_the_place_of_use() {
    let above = "package a;
public class Above { public String c§above; }";
    let below = "package a;
public class Below extends Above { Integer c§below; Integer low§low; public Below() {} }";
    let inside = "package a
import b.*
fun u() { K().c§below; K().low§low; Below().c§below }";
    let outside = "package b
import a.*
class K : Below() { fun t() { c§above; this.c§above } }
fun u() { K().c§above; Below().c§above }";
    check(&[
        ("src/a/Above.java", above),
        ("src/a/Below.java", below),
        ("src/a/Use.kt", inside),
        ("src/b/K.kt", outside),
    ]);
}

#[test]
fn the_function_that_needs_least_is_called() {
    let text = "package p
class C {
  fun a§a(x: Int = 1, y: Int = 2): Int = 1
  fun a§many(vararg b: String): Int = 2
  fun c§list(x: Int, vararg z: Int): Int = 2
  fun c§c(x: Int): Int = 1
  fun d(x: Int, y: Int = 1, z: Int = 2): Int = 1
  fun d§d(x: Int, y: Int = 1): Int = 1
  fun <T> f(x: T): Int = 1
  fun f§f(x: Any, y: Int = 1): Int = 1
  fun <T : Any> i§i(x: T): Int = 1
  fun i(x: Any, vararg y: Int): Int = 1
  fun h(x: Any?): Int = 1
  fun h§h(x: Any, y: Int = 1): Int = 1
  fun t(o: Any) { a§a(); a§many(\"\"); c§c(1); c§list(1, 2); d§d(1); f§f(o); i§i(o); h§h(o) }
}";
    check(&[("src/C.kt", text)]);
}

#[test]
fn a_value_that_can_be_null_does_not_fit_everywhere() {
    let java = "package p;
import q.Source;
public class J {
  public J value§text(String s) { return this; }
  public J value§plain(boolean b) { return this; }
  public J value§boxed(Boolean b) { return this; }
  public J value(Source b) { return this; }
  void run(boolean plain, Boolean boxed) {
    value§text(\"\"); value§plain(plain); value§plain(true); value§boxed(boxed);
  }
}";
    let kotlin = "package p
import q.Source
class K {
  fun value§kText(s: String?): K = this
  fun value§kPlain(s: Boolean): K = this
  fun value(s: Source?): K = this
  fun text§none(s: String): K = this
  fun text§some(s: Any?): K = this
}
fun run(j: J, k: K, some: Boolean?) {
  j.value§text(\"\"); j.value§plain(true); j.value§?(some)
  k.value§kText(\"\"); k.value§kPlain(true)
  k.text§some(null); k.text§none(\"\")
}";
    check(&[("src/J.java", java), ("src/K.kt", kotlin)]);
}

#[test]
fn a_lambda_makes_only_functional_interfaces() {
    let text = "package p
import p.In.Fun
import p.In.Plain
import q.*
interface In { interface Plain { fun y() }; fun interface Fun§fun { fun z() } }
fun t() { Plain§class { 1 }; Fun§fun { } }";
    let other = "package q
class Plain§class(val f: () -> Int)
class Fun(val f: () -> Int)";
    check(&[("src/p/A.kt", text), ("src/q/B.kt", other)]);
}
