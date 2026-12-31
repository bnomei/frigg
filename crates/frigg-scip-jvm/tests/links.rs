//! Name resolution in small Java and Kotlin projects.
//!
//! References marked `§word` must link to declarations with the same marker. `§?` expects
//! an open name, `§-` an outside reference and `§_` no reference.

use std::collections::{BTreeMap, BTreeSet};

use frigg_scip::check::{Texts, run};
use frigg_scip::{File, Guess, Language, Occurrence, Place, update};
use frigg_scip_jvm::Jvm;

const UNREADABLE: &str = "Nobody can read this.";

/// Strip markers and record their positions in the unmarked text.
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

/// Expect `count` unfinished files. [`UNREADABLE`] files are listed but fail to load.
#[track_caller]
fn check_unfinished(files: &[(&str, &str)], count: usize) {
    let mut texts = Texts::new();
    let mut expected = BTreeMap::new();
    for (path, text) in files {
        let (plain, marks) = marks(text);
        texts.insert((*path).to_owned(), plain);
        // Files in other languages have no document.
        if !marks.is_empty() {
            expected.insert(*path, marks);
        }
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
            // `new T()` also references the class; compare only the constructor when present.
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
            "-" => {
                let is_outside = |symbol: &String| symbol.starts_with("frigg outside ");
                let is_right = !symbols.is_empty() && symbols.iter().all(is_outside);
                assert!(is_right, "{at}: {symbols:?}");
            }
            "_" => assert!(symbols.is_empty(), "{at}: {symbols:?}"),
            _ => {
                let declared = declared.entry(word.clone()).or_default();
                let is_right = !symbols.is_empty() && symbols.is_subset(declared);
                assert!(is_right, "{at}: {symbols:?} instead of {declared:?}");
            }
        }
    }
}

/// Partial edits of `«…»` must preserve links or leave them open. Omitting the suffix
/// can also remove a declaration, allowing an absent or outside reference.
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
    // Set `TYPING` to check every character boundary instead of sampling.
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
                let is_right = found.map_or(rest.is_empty(), |found| {
                    let is = |prefix| found.iter().any(|symbol| symbol.starts_with(prefix));
                    found == symbols || is("frigg open ") || rest.is_empty() && is("frigg outside ")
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
fn java_click_handlers_capture_outer_fields_and_locals() {
    let java = "package app;
import android.view.View;
import android.view.View.OnClickListener;
class Adapter extends outside.BaseAdapter {
  private Events listener§outer;
  private Item current§current;
  void bind(View button, Item next§next) {
    button.setOnClickListener(new OnClickListener() {
      public void onClick(View v) { listener§outer.remove§remove(current§current); }
    });
    button.setOnClickListener(new OnClickListener() {
      public void onClick(View v) { listener§outer.change§change(current§current, next§next); }
    });
    button.setOnClickListener(v -> listener§outer.copy§copy(current§current));
  }
  void shadow(View button, Other listener§local) {
    button.setOnClickListener(new OnClickListener() {
      public void onClick(View v) { listener§local.remove§other(current§current); }
    });
    button.setOnClickListener(new OnClickListener() {
      Events listener§inner;
      public void onClick(View v) { listener§inner.remove§remove(current§current); }
    });
    new outside.OnClickListener() {
      public void onClick(View v) { listener§?.remove§?(current§?); }
    };
  }
  int VISIBLE;
  View row(android.content.Context context) {
    return new View(context) { int visible() { return VISIBLE§?; } };
  }
  interface Events {
    void remove§remove(Item a);
    void change§change(Item a, Item b);
    void copy§copy(Item a);
  }
  interface Other { void remove§other(Item a); }
}
class Item {}";
    check(&[("app/Adapter.java", java)]);
}

#[test]
fn kotlin_inherits_the_click_listener_type_through_linear_layout() {
    let java = "package widgets;
import android.content.Context;
import android.view.View.OnClickListener;
import android.view.ViewGroup;
import android.widget.LinearLayout;
public class Header extends LinearLayout {
  public Header(Context context) { super(context); }
  public void setTitle§title(String title) {}
  public void setOnFlagListener§flag(OnClickListener listener) {}
  public void attach§attach(ViewGroup parent) { parent.addView§-(this); }
}
class Screen {
  void addView(Header header, int index) {}
  int VERTICAL;
  LinearLayout row(Context context) {
    return new LinearLayout(context) { int direction() { return VERTICAL§?; } };
  }
}";
    let kotlin = "package app
import android.content.Context
import android.widget.LinearLayout
import widgets.Header
class Panel(context: Context) : LinearLayout(context) {
  lateinit var header§header: Header
  fun bind(title: String, listener§listener: OnClickListener?) {
    header§header.setTitle§title(title)
    header§header.setOnFlagListener§flag(listener§listener)
    header§header.attach§attach(this)
  }
}
class Other(context: Context) : LinearLayout(context) {
  interface OnClickListener§own
  fun bind(listener: OnClickListener§own) {}
}";
    check(&[("widgets/Header.java", java), ("app/Panel.kt", kotlin)]);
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
    // Returning to `lib` through `app.Middle` does not restore package-private inheritance.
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
fn kotlin_links_an_implicit_invoke_on_the_opening_parenthesis_not_the_value() {
    let domain = "package domain
class Result(val text§text: String)
class Search§type {
  operator fun invoke§search(query§arg: String) = Result(query)
  operator fun invoke§number(id: Int) = Result(id.toString())
}";
    let screen = "package app
import domain.Search
class Screen(search§input: Search§type) {
  val results = listOf(\"text\").map { query -> search§input(§search query).text§text }
}
class Holder(val search§member: Search)
fun use(holder: Holder, action§action: (String) -> Unit) {
  holder.search§member /* gap */ (§number 1)
  (holder.search§member)(§search query§arg = \"text\")
  holder.search§member.invoke§search(§_\"text\")
  holder.search§member(§_outside.unknown())
  action§action(§_\"text\")
}";
    let test = "package app
import domain.Search
fun setup(search§value: Search) = Screen(§_search§input = search§value)";
    check(&[
        ("domain/src/main/kotlin/Search.kt", domain),
        ("app/src/main/kotlin/Screen.kt", screen),
        ("app/src/test/kotlin/ScreenTest.kt", test),
    ]);
}

#[test]
fn kotlin_resolves_invoke_on_the_selected_property_inside_an_uncertain_lambda() {
    let text = r#"package app
fun interface LoadTitle { operator fun invoke§load(): String? }
class Other(val retry: LoadTitle) { operator fun invoke() = 0 }
class Header : outside.Base() {
  private val loadTitle§title: LoadTitle by inject()
  private val retry: LoadTitle by inject()
  fun title(cached: String?): String = cached ?: run {
    val provider = loadTitle§title
    retry§?(§_)
    val fresh = loadTitle§title(§load) ?: error("missing title")
    fresh
  }
}"#;
    check(&[("Header.kt", text)]);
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
fn a_library_base_does_not_hide_a_single_direct_method() {
    let java = "package a;
class Adapter extends outside.Base {
  Adapter() { super§-(); }
  void update§update(java.util.List<outside.Item> data) {}
  void setValue§set(int value) {}
  void pick(int value) {} void pick(String value) {}
  void restore() { setValue§set(read()); pick§?(read()); }
}
class Setting extends androidx.preference.Preference {
  Setting§setting(android.content.Context context§context) { super§-(context§context); }
  Setting() { this§setting(null); }
}
class Option extends Setting { Option() { super§setting(null); } }
class Plain {}
class Custom extends Plain { Custom() { super§?(); } }
interface Marker {}
class Marked implements Marker { Marked() { super§-(); } }
class Failure extends RuntimeException { Failure() { super§-(); } }";
    let kotlin = "package a
class Other { fun update() {} }
class Screen {
  private val adapter = Adapter()
  fun show() { outside.observe { adapter.update§update(it.data); it.update§?(it.data) } }
}";
    check(&[("a/Adapter.java", java), ("a/Screen.kt", kotlin)]);
}

#[test]
fn java_static_factory_accepts_an_external_argument_with_unknown_ancestry() {
    let loader = "package app;
import android.content.Context;
import outside.log.Sink;
class Item {}
class Loader§loader extends outside.Base {
  private Loader(Context c, Sink sink) {}
  Loader§query(Context c, Sink sink, String query) {}
  Loader§items(Context c, Sink sink, Item... items) {}
  static Loader create§factory(Context c, Sink sink, final int limit) {
    return new Loader(c, sink) { int count() { return limit; } };
  }
  static void pick(Sink sink) {} static void pick(outside.Other sink) {}
  static void many(Sink... sinks) {}
  void attach(Sink sink) {}
}";
    let usage = "package app;
import android.content.Context;
import outside.log.testing.TestSink;
class Use {
  final TestSink sink = new TestSink();
  void test(Context c) {
    int limit = 1;
    Loader value = Loader§loader.create§factory(c, sink, limit);
    new Loader§items(c, sink, new Item()); new Loader§query(c, sink, \"text\");
    Loader.create§?(c, sink); Loader.create§?(c, sink, false);
    Loader.pick§?(sink); Loader.many§?(sink); value.attach§?(sink);
  }
}";
    check(&[
        ("src/main/java/app/Loader.java", loader),
        ("src/test/java/app/Use.java", usage),
    ]);
}

#[test]
fn generated_app_resources_can_have_local_xml_definitions() {
    check(&[
        (
            "app/ui/Screen.kt",
            "package app.ui\nimport app.R\nfun label() = R.string.clear§?\n\
             fun icon() = app.notifications.R.drawable.badge§?\n\
             fun system() = android.R.string.cancel§-",
        ),
        (
            "app/notifications/Alert.kt",
            "package app.notifications\nclass Alert",
        ),
        (
            "app/ui/Imported.kt",
            "package app.ui\nimport app.R.string\nimport android.R.string as systemStrings\n\
             fun message() = string.empty§?\nfun cancel() = systemStrings.cancel§-",
        ),
        (
            "app/Menu.java",
            "package app; import app.R; class Menu { int id = R.id.item§?; }",
        ),
    ]);
}

#[test]
fn generated_app_resources_follow_kotlin_class_aliases() {
    let screen = "package app.ui
import app.settings.R as settingsR
import app.settings.BuildConfig as ConfigR
import android.R as systemR
import outside.Resources as OtherR
import written.R as SourceR
fun label() = settingsR.string.settings_title§?
fun config() = ConfigR.string.settings_title§-
fun system() = systemR.string.cancel§-
fun other() = OtherR.string.settings_title§-
fun shadow(settingsR§local: outside.Resources) = settingsR§local.string.settings_title§-
fun source() = SourceR.string.title§title
fun missing() = SourceR.unknown.settings_title§-";
    let test = "package app.ui
import app.settings.R as SettingsR
fun labelInTest() = SettingsR.string.settings_title§?";
    check(&[
        (
            "app/settings/Settings.kt",
            "package app.settings\nclass Settings",
        ),
        ("app/ui/Screen.kt", screen),
        ("app/ui/NavigationTest.kt", test),
        (
            "written/R.kt",
            "package written\nobject R { object string { const val title§title = 1 } }",
        ),
    ]);
}

#[test]
fn protobuf_dsl_properties_need_their_own_message_receiver() {
    let schema = r#"option java_package = "app";
option java_multiple_files = true;
message Profile {
  map<string, bool> saved_items = 1;
  repeated string old_keys = 2 [deprecated = true];
  bool isReady = 3;
  message Nested { string hidden_name = 1; }
  option deprecated = true;
}
message Other { string title_text = 1; }
enum Mode { NORMAL = 0; BEFORE = -1; }"#;
    let kotlin = "package app
import androidx.datastore.core.DataMigration§-
import lib.Foreign
fun ProfileKt§?.Dsl§?.edit(other: Foreign) {
    savedItems§?.clear()
    this.isReady§? = false
    val oldKeys§local = 1
    use(oldKeys§local, this.oldKeys§?, other.savedItems§-, hiddenName§-, titleText§-)
}
fun migrate(p: Profile§?, o: Other§?, ext: Foreign, d: ProfileKt§?.Dsl§?) {
    p.copy§? { savedItems§?.clear(); this.oldKeys§?.clear(); titleText§- }
    p.copy { o.copy { savedItems§- }; ext.copy { savedItems§- } }
    o.copy§? { titleText§? = isReady§- }
    ext.copy { savedItems§- }
    val local: Profile = p
    local.copy§? { isReady§? = true }
    val p: Foreign = ext
    p.copy { savedItems§- }
    use(d.savedItems§?, ext.savedItems§-, savedItems§-, Mode§?.BEFORE§?)
}
fun ModeKt§-.Dsl§-.notAMessage() = savedItems§-";
    let imported = "package app
import lib.ProfileKt§-
import lib.Profile§-
fun ProfileKt§-.Dsl§-.edit() = savedItems§-
fun use(p: Profile§-) = p.copy { savedItems§- }";
    let aliases = "package app
import lib.external§- as savedItems
import lib.copy§-
fun ProfileKt§?.Dsl§?.readAlias() = savedItems§-
fun copyOther(p: Profile§?) = p.copy§- { isReady§- }";
    let other = "package elsewhere
fun ProfileKt§-.Dsl§-.edit() = savedItems§-
fun use(p: Profile§-) = p.copy { savedItems§- }";
    check(&[
        ("schemas/src/main/proto/data.proto", schema),
        ("app/Use.kt", kotlin),
        ("app/Imported.kt", imported),
        ("app/Aliases.kt", aliases),
        ("elsewhere/Use.kt", other),
        (
            "app/Java.java",
            "package app; class Java { ProfileKt§- x; Profile§? y; }",
        ),
    ]);
    let real = "package app
object ProfileKt§object { class Dsl§dsl(val savedItems§property: Int) }
fun ProfileKt§object.Dsl§dsl.read() = savedItems§property";
    check(&[("data.proto", schema), ("app/Real.kt", real)]);
}

#[test]
fn protobuf_dsl_field_edits_invalidate_unchanged_kotlin() {
    let mut texts = Texts::from([
        (
            "Use.kt".into(),
            "package app\nfun ItemKt.Dsl.get() = itemName\nfun edit(p: Item) = p.copy { itemName }"
                .into(),
        ),
        (
            "Unrelated.kt".into(),
            "package other\nfun get() = itemName".into(),
        ),
    ]);
    let mut previous = run(&Jvm, &texts, None);
    for name in ["item_name", "new_name", "item_name"] {
        let schema = format!(
            "option java_package = \"app\"; option java_multiple_files = true; message Item {{ string {name} = 1; }}"
        );
        texts.insert("item.proto".into(), schema);
        let next = run(&Jvm, &texts, Some(&previous));
        assert_eq!(next.summary.unfinished, 0);
        assert_eq!(next.summary.resolved, 1);
        assert_ne!(next.documents["Use.kt"], previous.documents["Use.kt"]);
        assert_eq!(next.documents, run(&Jvm, &texts, None).documents);
        previous = next;
    }
}

#[test]
fn kotlin_can_delegate_to_a_longer_override_on_this() {
    let text = "package app
import outside.View
import outside.ViewGroup
import outside.FrameLayout
abstract class Activity : outside.Base()
abstract class Screen : Activity() {
  override fun setContentView(id: Int) {}
  override fun setContentView(view§view: View?) {
    setContentView§pair(view§view, FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT))
    setContentView§?(outside.read())
    setContentView§?(outside.read(), outside.params())
    setContentView§?(view, params = outside.params())
  }
  override fun setContentView§pair(view: View?, params: ViewGroup.LayoutParams?) {}
}
class Child : Screen() {
  override fun setContentView(view: View?) { setContentView§?(view, outside.params()) }
}
class Other : Activity() {
  override fun setContentView(view: View?) { setContentView§?(view, outside.params()) }
  override fun setContentView(view: View?, params: ViewGroup.LayoutParams?) {}
  fun setContentView(view: View?, width: Int) {}
}
fun use(base: outside.Base, view: View?) { base.setContentView§-(view, outside.params()) }";
    check(&[("app/Screen.kt", text)]);
}

#[test]
fn library_delegates_and_android_resources_preserve_the_receiver() {
    let extensions = "package lib
fun CharSequence.render§text(flags: Int = 0) = this
fun CharSequence.render(handler: Any) = this";
    let kotlin = "package app
import androidx.preference.*
import rikka.core.ktx.unsafeLazy
import lib.render
class Adapter(model: Any) : outside.Base() { fun refresh§refresh() {} }
class Other { fun refresh() {}; var isChecked = true }
class Screen : PreferenceFragmentCompat() {
  private val adapter by unsafeLazy§- { Adapter(load()) }
  private lateinit var toggle: TwoStatePreference
  fun show() {
    outside.observe { adapter.refresh§refresh() }
    toggle.isChecked§- = true
    val context = requireContext()
    context.getString§-(R.string.title).render§text().toString()
    \"title\".render§text()
    unknown().render§?()
  }
}";
    check(&[("lib/Text.kt", extensions), ("app/Screen.kt", kotlin)]);
}

#[test]
fn a_view_model_can_call_a_package_function_in_a_when_branch() {
    let helpers = "package app
internal fun stats§stats(items: List<Int>) = items.size
fun onCleared() {}
fun pick(i: Int?) {}
fun pick(s: String?) {}";
    let screen = "package app
import androidx.lifecycle.ViewModel
class Loaded(val data: List<Int>)
class Screen : ViewModel() {
  private fun state(load: Any) = when (load) {
    is Loaded -> { val count = stats§stats(load.data); count }
    else -> 0
  }
  fun check() { onCleared§-(); pick§?(null) }
}
class Unknown : outside.ViewModel() { fun state(load: Loaded) = stats§?(load.data) }";
    check(&[("app/Helpers.kt", helpers), ("app/Screen.kt", screen)]);
}

#[test]
fn a_view_model_initializer_distinguishes_launch_receivers() {
    let screen = "import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch
abstract class Base : ViewModel() { val scope get() = viewModelScope§- }
class Screen : Base() {
  val state§screen: StateFlow<Int>
    field = MutableStateFlow(0)
  init {
    scope.launch§- {
      state§screen
        .map { state§param -> state§param }
        .collect { val state§local = state§screen.value; state§local }
    }
    Worker().launch§worker { state§other }
  }
}
class Worker {
  val state§other = 0
  fun launch§worker(block: Worker.() -> Unit) { block() }
}";
    check(&[("Screen.kt", screen)]);
}

#[test]
fn a_lifecycle_observer_takes_a_value_not_a_receiver() {
    let service = "package app
import androidx.lifecycle.Observer
class Alarm(val count§count: Int)
class Motor { var active§motor = false }
class Service : outside.Service() {
  private val motor = Motor()
  private var active§service = false
  private val observer = Observer<Alarm> { alarm ->
    if (motor.active§motor) motor.apply { active§motor = false }
    active§service = alarm.count§count > 0
  }
}";
    let other = "package app
import outside.Observer
class Other {
  private var active = false
  private val observer = Observer<Alarm> { alarm -> active§? = true }
}";
    check(&[("app/Service.kt", service), ("app/Other.kt", other)]);
}

#[test]
fn room_transactions_keep_an_imported_lazy_database_and_distinct_dao_calls() {
    let schema = "package app
import androidx.room3.RoomDatabase
class Visit { interface Dao { suspend fun insert§visits(vararg rows: Visit) } }
class Event { interface Dao { suspend fun insert§events(vararg rows: Event) } }
interface Log { suspend fun insert§log(row: String) }
abstract class Store : RoomDatabase() {
  abstract fun visits§getVisits(): Visit.Dao
  abstract fun events§getEvents(): Event.Dao
  abstract fun log§getLog(): Log
}
object Provider {
  private var factory: (() -> Store)? = null
  internal val database§db by lazy { checkNotNull(factory) { \"not ready\" }.invoke() }
}";
    let use_store = "package app
import androidx.room3.PooledConnection
import androidx.room3.withReadTransaction
import androidx.room3.withWriteTransaction
import app.Provider.database
fun PooledConnection.audit§audit() {}
object Writer {
  suspend fun write(visits: List<Visit>, events: List<Event>, other: Other) {
    database§db.withWriteTransaction§- {
      audit§audit()
      database§db.visits§getVisits().insert§visits(*visits.toTypedArray())
      database§db.events§getEvents().insert§events(*events.toTypedArray())
      database§db.log§getLog().insert§log(\"done\")
    }
    database§db.withReadTransaction§- { database§db.visits§getVisits() }
    other.withWriteTransaction§own { database§other }
    unknown().withWriteTransaction { database§? }
  }
}
class Other {
  val database§other = 1
  fun withWriteTransaction§own(block: Other.() -> Unit) { block() }
}";
    check(&[("app/Store.kt", schema), ("app/Writer.kt", use_store)]);
}

#[test]
fn component_activity_resolves_package_functions_inside_nested_lambdas() {
    let ui = "package app
import androidx.compose.runtime.Composable
@Composable fun AppTheme§theme(content: @Composable () -> Unit) { content() }
@Composable fun NavGraph§graph(start: Int = 0) {}";
    let activity = "package app
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.runtime.Composable
class Main : ComponentActivity() {
  override fun onCreate(state: Bundle?) {
    super.onCreate§-(state)
    setContent§- { AppTheme§theme { NavGraph§graph() } }
  }
}
class Unknown : outside.ComponentActivity() {
  @Composable fun show() { AppTheme§? { NavGraph§?() } }
}";
    let preview = "package app.preview
import androidx.compose.runtime.Composable
import app.AppTheme§theme
@Composable fun preview() { AppTheme§theme {} }";
    check(&[
        ("app/Ui.kt", ui),
        ("app/Main.kt", activity),
        ("app/preview/Preview.kt", preview),
    ]);
}

#[test]
fn compose_delegation_preserves_the_state_flow_element_type() {
    let model = "package app
import kotlinx.coroutines.flow.StateFlow
data class Form(val title§title: String, val description§description: String)
class Model(val uiState§flow: StateFlow<Form>)";
    let screen = "package app
import androidx.compose.runtime.getValue
import androidx.lifecycle.compose.collectAsStateWithLifecycle
fun screen(model: Model) {
  val uiState§local by model.uiState§flow.collectAsStateWithLifecycle§-()
  content(title§first = uiState§local.title§title, description§second = uiState§local.description§description)
}
fun content(title§first: String, description§second: String) {}";
    check(&[("app/Model.kt", model), ("app/Screen.kt", screen)]);
}

#[test]
fn hilt_creation_callbacks_use_the_specified_factory() {
    let models = "package model
import androidx.lifecycle.ViewModel
class Feed : ViewModel() { interface Factory { fun create§feed(key: String): Feed } }
class Inbox : ViewModel() { interface Factory { fun create§inbox(key: String): Inbox } }
class Topic : ViewModel() { interface Factory { fun create§topic(key: String): Topic } }";
    let entries = "package ui
import androidx.hilt.lifecycle.viewmodel.compose.hiltViewModel
import androidx.lifecycle.ViewModel
import model.Feed
import model.Inbox
import model.Topic
import model.Topic.Factory
fun show(viewModel: ViewModel) {}
fun entries(key: String) {
  show(viewModel = hiltViewModel§-<Feed, Feed.Factory> { it.create§feed(key) })
  val inbox = hiltViewModel§-<Inbox, Inbox.Factory> {
    it.create§inbox(key)
  }
  show(viewModel = hiltViewModel§-<Topic, Factory>(key = key) { factory ->
    factory.create§topic(key)
  })
  hiltViewModel<Feed, Missing> { it.create§?(key) }
}
class Shadow {
  fun <V, F> hiltViewModel§own(block: (Factory) -> V): V = TODO()
  fun read(key: String) = hiltViewModel§own<Topic, Feed.Factory> { it.create§topic(key) }
}";
    let unrelated = "package other
import external.hiltViewModel
import model.Feed
fun read(key: String) = hiltViewModel<Feed, Feed.Factory> { it.create§?(key) }";
    check(&[
        ("model/Models.kt", models),
        ("ui/Entries.kt", entries),
        ("other/Unrelated.kt", unrelated),
    ]);
}

#[test]
fn compose_extensions_require_the_imports_and_matching_receivers() {
    let no_get = "package app
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import kotlinx.coroutines.flow.StateFlow
class Form(val title§title: String)
fun read(flow: StateFlow<Form>) {
  val state = flow.collectAsStateWithLifecycle()
  state.value§-.title§title
  val form by state
  form.title§?
}";
    let no_collect = "package app
import androidx.compose.runtime.getValue
import kotlinx.coroutines.flow.StateFlow
fun readWithoutImport(flow: StateFlow<Form>) {
  val form by flow.collectAsStateWithLifecycle()
  form.title§?
}";
    let unrelated = "package other
import app.Form
import androidx.compose.runtime.getValue
import androidx.lifecycle.compose.collectAsStateWithLifecycle
class StateFlow<T>
class State<T>(val value: T)
fun read(flow: StateFlow<Form>, state: State<Form>) {
  val first by flow.collectAsStateWithLifecycle()
  val second by state
  first.title§?
  second.title§?
}";
    check(&[
        ("app/NoGet.kt", no_get),
        ("app/NoCollect.kt", no_collect),
        ("other/Unrelated.kt", unrelated),
    ]);
}

#[test]
fn a_file_observer_copies_listeners_without_losing_the_element_type() {
    let kotlin = "package app
import android.os.FileObserver
import java.util.*
interface Listener { fun changed§listener() }
interface Other { fun changed§other() }
class Observer(path: String) : FileObserver(path, DELETE) {
  private val listeners§listeners = mutableSetOf§-<Listener>()
  override fun onEvent(event: Int, path: String?) {
    ArrayList(listeners§listeners).forEach { it.changed§listener() }
  }
}
abstract class Custom(path: String) : FileObserver(path) {
  fun <T> mutableSetOf§factory(): MutableSet<Other> = HashSet()
  private val listeners = mutableSetOf§factory<Listener>()
  fun notifyAllListeners() { ArrayList(listeners).forEach { it.changed§other() } }
}
class Unknown : outside.FileObserver() {
  private val listeners = mutableSetOf<Listener>()
  fun notifyAllListeners() { ArrayList(listeners).forEach { it.changed§?() } }
}";
    check(&[("app/Observer.kt", kotlin)]);
}

#[test]
fn java_uses_the_bound_of_a_return_only_parameter_before_a_dot() {
    check(&[(
        "Adapter.java",
        "import rikka.recyclerview.BaseRecyclerViewAdapter;
class Item { public int hashCode§item() { return 1; } }
class Adapter extends BaseRecyclerViewAdapter<rikka.recyclerview.ClassCreatorPool> {
  <T extends Item> T first() { return null; }
  <T> T identity(T value) { return value; }
  void use(int index) {
    getItemAt§-(index).hashCode§-();
    this.<Item>getItemAt(index).hashCode§item();
    this.first().hashCode§item();
    identity(missing()).hashCode§?();
  }
}",
    )]);
}

#[test]
fn kotlin_follows_self_bounds_on_nested_java_builders() {
    let screen = "package api;
public class Screen {
  public static class CaptureArgs {
    public static class Builder<T extends CaptureArgs.Builder<T>> {
      public T setSourceCrop§crop(int crop) { return null; }
      public CaptureArgs build§screen() { return null; }
      public <T> T other() { return null; }
    }
  }
  public static class Display extends CaptureArgs.Builder<Display> {
    public CaptureArgs build§display() { return null; }
  }
}";
    let internal = "package api;
public class Internal {
  public static class CaptureArgs {
    public static class Builder<T extends Internal.CaptureArgs.Builder<T>> {
      public T setSourceCrop§inside(int crop) { return null; }
      public Internal.CaptureArgs build§internal() { return null; }
    }
  }
}";
    let kotlin = "package app
import api.Screen
import api.Internal
fun capture(crop: Int) {
  Screen.CaptureArgs.Builder().setSourceCrop§crop(crop).build§screen()
  Internal.CaptureArgs.Builder().setSourceCrop§inside(crop).build§internal()
  val builder = Screen.Display()
  builder.build§display()
  builder.setSourceCrop§crop(crop).build§display()
  Screen.CaptureArgs.Builder().other().build§?()
}";
    check(&[
        ("api/Screen.java", screen),
        ("api/Internal.java", internal),
        ("app/Use.kt", kotlin),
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
  val x = maybe ?: (b as A); b.own§?()
  maybe?.with(c as A); c.own§?()
  if (d !is A) maybe?.let { stop() }; d.own§?()
  if (e !is A) stop(); e.own§a()
  val g: Any = a; if (g !is B) { if (maybe == null) null else return }; g.only§?()
  a.with(maybe as A); maybe.own§a()
}",
    )]);
}

// A modifier alone attaches to the next member and does not trigger recovery.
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
fn java_calls_only_applicable_static_companion_overloads() {
    let kotlin = "package app
import android.content.Context
import androidx.appcompat.app.AppCompatActivity
import outside.Component
abstract class BaseActivity : AppCompatActivity()
class Account
class Search
class Home : BaseActivity() {
  fun launch(account: Account) {}
  companion object : Component {
    @JvmStatic fun launch§one(context: Context) {}
    @JvmStatic fun launch§account(context: Context, account: Account) {}
    fun launch§uuid(context: Context, uuid: String) {}
    @JvmStatic @JvmOverloads
    fun display§display(context: Context, search: Search?, a: Boolean, b: Boolean, clear: Boolean = true) {}
    @JvmStatic fun refresh§refresh(context: Context, clear: Boolean = true) {}
  }
}
fun route(context: Context, uuid: String) {
  Home.launch§one(context); Home.launch§uuid(context, uuid); Home.refresh§refresh(context)
}
class Closed { companion object {
  @JvmStatic fun pick(account: Account) {}
  fun pick(search: Search) {}
  @JvmStatic fun choose(account: Account?) {}
  @JvmStatic fun choose(search: Search?) {}
} }";
    let java = "package app;
class Compose extends BaseActivity {
  void run(Account account, Search search, String uuid) {
    Home.launch§one(this); Home.launch§account(this, account);
    Home.launch§?(this, uuid); Home.Companion.launch§uuid(this, uuid);
    Home.display§display(this, search, false, true); Home.display§display(this, search, false, true, false);
    Home.refresh§?(this); Home.refresh§refresh(this, true);
    Closed.pick§?(search); Closed.choose§?(null);
  }
}
class Other extends outside.AppCompatActivity { void run() { Home.launch§?(this); } }";
    check(&[("app/Home.kt", kotlin), ("app/Compose.java", java)]);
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
    // The JVM `actual` lacks the companion present on the other platform.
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
fn a_checked_element_in_a_fragment_selects_the_list_overload() {
    let kotlin = "package p
import androidx.fragment.app.Fragment
import outside.unknown
class Item(val folder§folder: Int)
class Store {
  fun update§ids(a: Int, ids: List<Int>, flag: Int, state: Boolean) {}
  fun update§items(a: Int, f: Int, items: List<Item>, flag: Int, state: Boolean) {}
  fun update§uid(a: Int, f: Int, uid: String?, flag: Int, state: Boolean) {}
}
class Screen : Fragment() {
  private var item§field: Item? = null
  fun change(store: Store, ids: List<Int>, uid: String?) {
    val item§local = checkNotNull§-(this.item§field)
    store.update§items(1, item§local.folder§folder, listOf§-(item§local), 2, true)
    store.update§ids(1, ids, 2, true)
    store.update§uid(1, 3, uid, 2, true)
    store.update§?(1, 3, listOf(unknown()), 2, true)
  }
}
class Other : outside.Base() {
  fun change(store: Store, item: Item) = store.update§?(1, 3, listOf(item), 2, true)
}";
    check(&[("src/p/Screen.kt", kotlin)]);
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
fn an_unknown_kotlin_receiver_only_leaves_plausible_java_calls_open() {
    let java = "package p;
public class Hidden {
  public int getBoundsInScreen§getter() { return 0; }
  public int getPoint(int index) { return index; }
  public void getPoints(int... indices) {}
}";
    let kotlin = "package app
import p.Node
import p.Hidden
fun use(node: Node, hidden: Hidden, bounds: Int) {
  node.getBoundsInScreen§-(bounds)
  node.getBoundsInScreen§?()
  node.getPoint§?(bounds)
  node.getPoints§?(1, 2)
  hidden.getBoundsInScreen§getter()
}";
    check(&[("src/p/Hidden.java", java), ("src/app/Use.kt", kotlin)]);
}

#[test]
fn unknown_arguments_hint_at_private_methods_and_protected_hooks_of_the_innermost_class() {
    let app = "package app
import lib.Source
class Result { fun consume() {} }
class App : lib.Base() {
  fun init(known: String) {
    switchLanguage§?(Source.locale(this)).consume§?()
    switchLanguage§app(known)
    this.switchLanguage§?(Source.locale(this))
    // switchLanguage§_(Source.locale(this))
    lib.observe { switchLanguage§?(Source.locale(this)) }
    val listener = object : lib.Listener {
      override fun changed(value: String) {
        switchLanguage§?(value)
        switchLanguage§?(Source.locale(this))
      }
    }
    fun switchLanguage(value: Int) {}
    switchLanguage§?(Source.locale(this))
  }
  private fun switchLanguage§app(value: String) = Result()
}";
    let settings = "package app
class Settings : lib.Base() {
  fun init(binding: lib.Binding?) {
    switchLanguage§?(binding!!.group)
    switchDebugMode§?(binding!!.debug)
    switchLanguage(binding!!.group, 2)
    rival§?(binding!!.group)
    many(binding!!.group)
    visible(binding!!.group)
  }
  private fun switchLanguage(group: lib.Group) {}
  private fun switchDebugMode(switchDebugMode: lib.Button) {}
  private fun rival(group: Int) {}
  private fun rival(group: String) {}
  private fun many(vararg group: String) {}
  fun visible(group: String) {}
}";
    let receiver = "package app
import java.util.Date
abstract class Receiver : lib.Base() {
  protected abstract fun onEvent§hook(id: Int, text: String?, start: Date): Result
  protected fun concrete(id: Int, text: String?) {}
  abstract fun exposed(id: Int, text: String?)
  fun dispatch(id: Int, date: Date) {
    onEvent§?(id, saved, start).consume§?()
    onEvent§hook(id, null, date)
    this.onEvent§?(id, saved, start)
    onEvent§?(id, saved)
    onEvent§?(id, 1, start)
    onEvent§?(id, saved, start = start)
    concrete§?(id, saved)
    exposed§?(id, saved)
  }
  companion object {
    private var saved: String? = null
    private var start: Date = Date()
  }
}
abstract class Inherited : Receiver() {
  fun again(id: Int, source: lib.Source) { onEvent§?(id, source.text, source.start) }
}";
    let others = "package app
import java.util.Date
abstract class Child : Receiver() {
  override fun onEvent(id: Int, text: String?, start: Date) = Result()
}
class Other { fun onEvent(id: Int, text: String?, start: Date) = Result() }";
    let files = [
        ("App.kt", app),
        ("Settings.kt", settings),
        ("Receiver.kt", receiver),
        ("Others.kt", others),
    ];
    check(&files);

    let texts = files.map(|(path, text)| (path.to_owned(), marks(text).0));
    let run = run(&Jvm, &Texts::from(texts), None);
    for (path, line, method) in [
        ("App.kt", 6, "switchLanguage"),
        ("Settings.kt", 4, "switchLanguage"),
        ("Receiver.kt", 8, "onEvent"),
    ] {
        let doc = &run.documents[path];
        let hint = |name: &str| {
            let target = doc
                .declarations
                .iter()
                .find(|d| d.name == name && d.kind == frigg_scip::SymbolKind::Method)
                .expect("method in this class");
            frigg_scip::open_candidate_symbol(Jvm::NAME, &doc.symbols[target.symbol as usize])
        };
        let hints = doc.occurrences.iter().filter_map(|o| {
            let symbol = &doc.symbols[o.symbol as usize];
            symbol.starts_with("frigg open jvm guess ").then(|| {
                let p = o.place;
                assert_eq!(p.start_column, p.end_column);
                (p.start_line + 1, p.start_column + 1, symbol.clone())
            })
        });
        let mut expected = vec![(line, 5, hint(method))];
        if path == "Settings.kt" {
            expected.push((5, 5, hint("switchDebugMode")));
        }
        assert_eq!(hints.collect::<Vec<_>>(), expected, "{path}");
    }
}

#[test]
fn an_unknown_receiver_only_hints_at_a_unique_member_extension() {
    let kotlin = "package app
import android.content.Intent
class Result { fun consume§use() {} }
class Presenter {
  private fun Array<String>.toAddressArray§array() = Result()
  private fun String.rival() {}
  private fun Array<String>.rival() {}
  fun read(intent: Intent, known: Array<String>, text: String) {
    intent.getStringArrayExtra(Intent.EXTRA_EMAIL)?.toAddressArray§?()?.consume§?()
    val unknown = intent.getStringArrayExtra(Intent.EXTRA_CC)
    unknown?.toAddressArray(1)
    unknown?.rival§?()
    text.toAddressArray()
    known.toAddressArray§array().consume§use()
  }
}";
    let java = "package app;
class MailTo {
  private static void toAddressArray§java(String value) {}
  void read(String value) { toAddressArray§java(value); }
}";
    let files = [("Presenter.kt", kotlin), ("MailTo.java", java)];
    check(&files);

    // Only the first open call gets a zero-width hint, at the start of its name.
    let texts = files.map(|(path, text)| (path.to_owned(), marks(text).0));
    let run = run(&Jvm, &Texts::from(texts), None);
    let doc = &run.documents["Presenter.kt"];
    let name = "toAddressArray";
    let target = doc
        .declarations
        .iter()
        .find(|d| d.name == name)
        .expect("private extension");
    let hint = frigg_scip::open_candidate_symbol(Jvm::NAME, &doc.symbols[target.symbol as usize]);
    let open = frigg_scip::open_symbol(&Jvm, name);
    let sites = doc.occurrences.iter().filter(|o| !o.is_definition);
    let sites = sites.map(|o| (o.place, &doc.symbols[o.symbol as usize]));
    let (at, _) = sites
        .clone()
        .find(|(_, symbol)| **symbol == open)
        .expect("unresolved call");
    let start = Place {
        end_column: at.start_column,
        ..at
    };
    let hints = sites
        .clone()
        .filter(|(_, s)| s.starts_with("frigg open jvm guess "));
    assert_eq!(hints.collect::<Vec<_>>(), [(start, &hint)]);
    assert_eq!(sites.filter(|(place, _)| *place == at).count(), 1);
}

#[test]
fn unknown_lambda_receivers_only_hint_at_a_private_property_of_the_innermost_class() {
    let screen = "package app
import api.observe§observe
class Screen {
  private val model§own: Model by inject()
  val exposed: Model by inject()
  private var mutable: Model = Model()
  private val inferred = Model()
  private val rival: Model by inject()
  private fun rival() {}
  fun bind(source: lib.Source, theme: lib.Theme, other: Other) {
    source.view().apply {
      setContent {
        theme.WithTheme {
          model§?.observe§? { effect -> effect.consume§?() }
          exposed§?.read§?()
          mutable§?.read§?()
          inferred§?.read§?()
          rival§?.read§?()
          other.model§other.read§read()
          val model§local = Model()
          model§local.read§read()
        }
      }
    }
    model§own.observe§observe { effect -> effect.consume§consume() }
    other.apply { model§other.read§read() }
  }
  inner class Nested {
    fun bind(source: lib.Source) { source.view().apply { setContent { model§?.read§?() } } }
  }
}";
    let models = "package app
class Model { fun read§read() {} }
class Effect { fun consume§consume() {} }
class Other { val model§other = Model() }";
    let api = "package api
fun app.Model.observe§observe(handle: (app.Effect) -> Unit) {}";
    let files = [("Screen.kt", screen), ("Model.kt", models), ("Api.kt", api)];
    check(&files);

    let texts = files.map(|(path, text)| (path.to_owned(), marks(text).0));
    let run = run(&Jvm, &Texts::from(texts), None);
    let doc = &run.documents["Screen.kt"];
    let target = doc
        .declarations
        .iter()
        .find(|d| d.name == "model" && d.kind == frigg_scip::SymbolKind::Property)
        .expect("private property");
    let hint = frigg_scip::open_candidate_symbol(Jvm::NAME, &doc.symbols[target.symbol as usize]);
    let sites = doc.occurrences.iter().filter(|o| !o.is_definition);
    assert_eq!(
        sites.clone().filter(|o| o.symbol == target.symbol).count(),
        1
    );
    let hints = sites.filter_map(|o| {
        let symbol = &doc.symbols[o.symbol as usize];
        symbol.starts_with("frigg open jvm guess ").then(|| {
            let p = o.place;
            assert_eq!(p.start_column, p.end_column);
            (p.start_line + 1, p.start_column + 1, symbol)
        })
    });
    assert_eq!(hints.collect::<Vec<_>>(), [(14, 11, &hint)]);
}

#[test]
fn a_shadowable_private_val_only_hints_at_the_first_unambiguous_named_call() {
    use frigg_scip::SymbolKind;

    let api = "package api
interface Exporter {
  suspend fun export(source: Int, destination: Int): Receipt
  fun save(data: String)
  fun save(data: Int)
}
class Receipt { fun consume(id: Int) {} }";
    // A project `launch` leaves the imported extension's receiver shape but not its type.
    let screen = "package ui
import api.Exporter
import kotlinx.coroutines.launch
class Other { fun launch() {}; fun export§other(source: Int, destination: Int) {} }
fun render(block: suspend lib.Scope.() -> Unit) {}
class Screen {
  private val service: Exporter by inject()
  private var mutable: Exporter = make()
  fun send(owner: lib.Owner, other: Other) {
    owner.lifecycleScope.launch {
      service§?.export§?(source§? = owner.src(), destination§? = owner.dst()).consume§?(id = 1)
      service§?.export§?(wrong = 1, destination = 2)
      service§?.export§?(source = 1)
      service§?.export§?(source = 1, destination = false)
      service§?.export§?(1, 2)
      service§?.save§?(data = owner.src())
      mutable§?.export§?(source = 1, destination = 2)
      val service§local = other
      service§local.export§other(source = 1, destination = 2)
    }
    render {
      service§?.export§?(destination = 2, source = 1)
    }
  }
}";
    let files = [("Screen.kt", screen), ("Api.kt", api)];
    check(&files);

    let texts = files.map(|(path, text)| (path.to_owned(), marks(text).0));
    let run = run(&Jvm, &Texts::from(texts), None);
    let target = |path: &str, name: &str, kind| {
        let doc = &run.documents[path];
        let declaration = doc
            .declarations
            .iter()
            .find(|d| d.name == name && d.kind == kind)
            .expect(name);
        &doc.symbols[declaration.symbol as usize]
    };
    let property = target("Screen.kt", "service", SymbolKind::Property);
    let method = target("Api.kt", "export", SymbolKind::Method);
    let result = target("Api.kt", "consume", SymbolKind::Method);
    let doc = &run.documents["Screen.kt"];
    let sites = doc.occurrences.iter().filter(|o| !o.is_definition);
    let hints = sites.filter_map(|o| {
        let symbol = &doc.symbols[o.symbol as usize];
        assert!(![property, method, result].contains(&symbol));
        symbol.starts_with("frigg open jvm guess ").then(|| {
            let p = o.place;
            assert_eq!(p.start_column, p.end_column);
            (p.start_line + 1, p.start_column + 1, symbol)
        })
    });
    let receiver = frigg_scip::open_candidate_symbol(Jvm::NAME, property);
    let call = frigg_scip::open_candidate_symbol(Jvm::NAME, method);
    assert_eq!(
        hints.collect::<Vec<_>>(),
        [
            (11, 7, &receiver),
            (11, 15, &call),
            (12, 7, &receiver),
            (13, 7, &receiver),
            (14, 7, &receiver),
            (15, 7, &receiver),
            (16, 7, &receiver),
            (22, 7, &receiver),
            (22, 15, &call),
        ]
    );
}

#[test]
fn a_library_base_can_hide_a_unique_kotlin_package_constant() {
    let intents = r#"package app
import android.content.Intent
internal const val ACTION = "ACTION§_"
const val OWN = "own"
const val RIVAL = "one"
private const val HIDDEN = "hidden"
@JvmField val FIELD = "field"
fun first() = Intent().apply { action = ACTION§? }
fun second() = Intent().apply { action = ACTION§? }"#;
    let service = r#"package app
import android.app.Service
import android.content.Intent
const val RIVAL = "two"
class Handler : Service() {
  val OWN§own = "mine"
  fun handle(intent: Intent) {
    when (intent.action) {
      ACTION§? -> OWN§own
      RIVAL§? -> FIELD§?
      HIDDEN -> "ACTION§_"
      else -> TAG§?
    }
  }
  fun shadow(ACTION§local: String) = ACTION§local
}
private const val TAG = "Handler""#;
    let files = [("Intents.kt", intents), ("Handler.kt", service)];
    check(&files);

    let texts = files.map(|(path, text)| (path.to_owned(), marks(text).0));
    let run = run(&Jvm, &Texts::from(texts), None);
    let intents = &run.documents["Intents.kt"];
    let target = intents
        .declarations
        .iter()
        .find(|d| d.name == "ACTION")
        .expect("package constant");
    let symbol = &intents.symbols[target.symbol as usize];
    let hint = frigg_scip::open_candidate_symbol(Jvm::NAME, symbol);
    let doc = &run.documents["Handler.kt"];
    let tag = doc
        .declarations
        .iter()
        .find(|d| d.name == "TAG")
        .expect("private file constant");
    let tag_hint = frigg_scip::open_candidate_symbol(Jvm::NAME, &doc.symbols[tag.symbol as usize]);
    let hints = doc.occurrences.iter().filter_map(|o| {
        let s = &doc.symbols[o.symbol as usize];
        assert_ne!(s, symbol);
        s.starts_with("frigg open jvm guess ").then(|| {
            let p = o.place;
            assert_eq!(p.start_column, p.end_column);
            (p.start_line + 1, p.start_column + 1, s)
        })
    });
    assert_eq!(
        hints.collect::<Vec<_>>(),
        [(9, 7, &hint), (12, 15, &tag_hint)]
    );
}

#[test]
fn a_library_receiver_can_hide_a_package_function_with_matching_named_arguments() {
    let cards = "package ui
class Result { fun consume() {} }
fun Card§card(item: String, onClick: () -> Unit) = Result()
fun Rival(item: String) {}
fun Rival(item: Int) {}
fun Shared(item: String) {}
class ScopeWithMember { fun Shared(item: String) {} }
fun layout(content: lib.Scope.() -> Unit) {}";
    let feed = r#"package ui
import lib.Scope
import lib.items
/** See [Card§_]. */
fun Scope.feed() {
  items(key = { it.id }) { item ->
    Card§?(item = item, onClick = {}).consume§?()
    "Card§_(item = item, onClick = {})"
    Card(item = item)
    Card(wrong = item, onClick = {})
    Card(item = 1, onClick = {})
    Card(item, {})
    item.Card(item = item, onClick = {})
    Rival§?(item = item)
    Shared§?(item = item)
  }
}
fun Scope.list() = items(itemContent = { item ->
  Card§?(onClick = {}, item = item)
})
fun Scope.shadow() = items(itemContent = { item ->
  fun Card§local(item: String, onClick: () -> Unit) {}
  Card§local(item = "local", onClick = {})
})
fun preview() = Card§card(item = "", onClick = {})
fun render() = layout {
  Card§?(item = "one", onClick = {}).consume§?()
  Card("two", {})
  Card(other = "three", onClick = {})
  Shared§?(item = "four")
}"#;
    let files = [("Cards.kt", cards), ("Feed.kt", feed)];
    check(&files);

    let texts = files.map(|(path, text)| (path.to_owned(), marks(text).0));
    let run = run(&Jvm, &Texts::from(texts), None);
    let cards = &run.documents["Cards.kt"];
    let target = cards
        .declarations
        .iter()
        .find(|d| d.name == "Card")
        .expect("package function");
    let symbol = &cards.symbols[target.symbol as usize];
    let hint = frigg_scip::open_candidate_symbol(Jvm::NAME, symbol);
    let doc = &run.documents["Feed.kt"];
    let sites = doc
        .occurrences
        .iter()
        .map(|o| (o.place, &doc.symbols[o.symbol as usize]));
    let hints = sites
        .clone()
        .filter(|(_, s)| s.starts_with("frigg open jvm guess "));
    let hints = hints.map(|(p, s)| {
        assert_eq!(p.start_column, p.end_column);
        (p.start_line + 1, p.start_column + 1, s)
    });
    assert_eq!(
        hints.collect::<Vec<_>>(),
        [(7, 5, &hint), (19, 3, &hint), (27, 3, &hint)]
    );
    assert_eq!(sites.filter(|(_, s)| *s == symbol).count(), 1);
}

#[test]
fn only_exact_captures_hint_at_a_positional_package_call_in_a_callback() {
    let helpers = "package ui
import android.content.Context
import android.net.Uri
class Result { fun consume() {} }
fun Card(item: String, onClick: () -> Unit) {}
fun openTab(context: Context, uri: Uri, color: Int) = Result()
fun flexible(context: Context, vararg urls: Uri) {}
fun rival(context: Context, uri: Uri, color: Int) {}
fun rival(context: Context, uri: Uri, color: String) {}
fun shared(context: Context, uri: Uri, color: Int) {}
class Other { fun shared(context: Context, uri: Uri, color: Int) {} }";
    let list = r#"package ui
import android.net.Uri
import androidx.compose.material3.MaterialTheme
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.platform.LocalContext
import lib.Scope
import lib.items
fun Scope.list() = items(itemContent = { item ->
  val context = LocalContext.current
  val url = Uri.parse(item.url)
  val background = MaterialTheme.colorScheme.background.toArgb()
  val wrong = "red"
  val unknown = item.color
  var mutable = 0
  openTab(context, url, background)
  Card§?(item = item, onClick = {
    openTab§?(context, url, background).consume§?()
    openTab(context, url)
    openTab(context, wrong, background)
    openTab(context, url, unknown)
    openTab(context, url, mutable)
    openTab(context, Uri.parse(item.url), background)
    openTab(context, url, color = background)
    item.openTab(context, url, background)
    flexible(context, url)
    rival(context, url, background)
    shared(context, url, background)
  })
})"#;
    let files = [("Helpers.kt", helpers), ("List.kt", list)];
    check(&files);

    let texts = files.map(|(path, text)| (path.to_owned(), marks(text).0));
    let run = run(&Jvm, &Texts::from(texts), None);
    let helpers = &run.documents["Helpers.kt"];
    let hint = |name: &str| {
        let target = helpers
            .declarations
            .iter()
            .find(|d| d.name == name)
            .expect("package function");
        frigg_scip::open_candidate_symbol(Jvm::NAME, &helpers.symbols[target.symbol as usize])
    };
    let doc = &run.documents["List.kt"];
    let hints = doc.occurrences.iter().filter_map(|o| {
        let symbol = &doc.symbols[o.symbol as usize];
        symbol.starts_with("frigg open jvm guess ").then(|| {
            let p = o.place;
            assert_eq!(p.start_column, p.end_column);
            (p.start_line + 1, p.start_column + 1, symbol)
        })
    });
    assert_eq!(
        hints.collect::<Vec<_>>(),
        [(16, 3, &hint("Card")), (17, 5, &hint("openTab"))]
    );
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
    assert!(can_guess("getBoundsInScreen"));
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
    // JUnit's Java assertion has no Kotlin smart-cast contract.
    let other = "package q
import org.junit.Assert.assertTrue
import p.*
class D(val a: A) { fun three() { assertTrue(a is B); a.go§a() } }";
    check(&[("src/A.kt", text), ("src/D.kt", other)]);
}

#[test]
fn a_check_that_is_open_says_nothing_about_a_value() {
    let main = "package p
open class A { open fun go§a() = 1 }
class B : A() { override fun go§b() = 2; fun own() = 3 }
class C(val a: A) {
  fun one() { require(a is B) { \"not $a\" }; a.go§b() }
}";
    let open = "package p
import q§_.*
class D(val a: A) {
  fun one() { a.go§a(); check§?(a is B); a.go§?(); a.own§?() }
  fun two() { check§?(a is B) { \"not $a\" }; a.go§?(); a.own§?() }
}";
    let half = "package q\nfun check(one: Boolean";
    let files = [
        ("src/Main.kt", main),
        ("src/Open.kt", open),
        ("src/q/Half.kt", half),
    ];
    check_unfinished(&files, 1);
}

#[test]
fn a_loop_without_a_body_leaves_what_is_behind_it_open() {
    let text = "package p
class A(val all: List<Int>) {
  fun f(): Int {
    for (one in all)
    val text = 1
    return text§?
  }
  fun g(): Int {
    for (one in all) print(one)
    val other§other = 1
    return other§other
  }
}";
    check(&[("src/A.kt", text)]);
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
            "src/Mid.java",
            "package p; class Mid extends Top { void d§mid(Object c) {} }",
        ),
        (
            "src/Low.java",
            "package p; class Low extends Mid { void f(boolean[] c, Object o) { d§?(c); d§mid(o); } }",
        ),
        (
            "src/Top.java",
            "package p; class Top { void d(boolean[] c) {} void f() { Top",
        ),
    ];
    check_unfinished(&files, 1);
}

#[test]
fn a_file_with_mistakes_only_matters_where_it_can_declare_something() {
    let near = "package p; public class Near§near { Known§known known; Lost§? lost; void f() { known.run§run(); } }";
    let far = "package q; import p.*;
class Far { Near§near near; Known§known known; Lost§? lost; Data§? data; }";
    let files = [
        (
            "a/src/main/java/p/Known.java",
            "package p; public class Known§known { public void run§run() {} }",
        ),
        ("a/src/main/java/p/Near.java", near),
        ("a/src/main/java/q/Far.java", far),
        (
            "a/src/main/java/p/Half.java",
            "package p; class Half { Known known; Lost lost; Data data; void f() {",
        ),
        // Template and test resource declarations are invisible to ordinary sources.
        (
            "a/src/main/templates/Template.java",
            "package ${package}; class Other { Near near; Far far; void f() {",
        ),
        (
            "a/src/test/resources/p/Near.java",
            "package p; class Near { Known known; Other other; void f() {",
        ),
        (
            "a/testData/Known.java",
            "package p; public class Known { public void run(int more) {} }",
        ),
        // Named packages cannot import from the default package.
        (
            "a/testing/Plain.java",
            "class Other { Near near; void f() {",
        ),
    ];
    check_unfinished(&files, 4);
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
fn kotlin_spread_requires_a_vararg_even_when_the_array_type_is_unknown() {
    let java = "package p;
public class Loader {
  public Loader§query(String query) {}
  public Loader§items(Item... items) {}
}
class Item {}";
    let kotlin = "package p
fun load(vararg items: Item) {
    val selected = external.fetch()
    object : Loader§items(*selected) {}
    object : Loader§items(*items) {}
    Loader§query(\"term\")
}";
    check(&[("src/p/Loader.java", java), ("src/p/Use.kt", kotlin)]);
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

#[test]
fn a_property_of_an_unknown_type_does_not_win_over_a_function() {
    let text = "package p
import lib.Source
interface Channel { val buffer§value: Source; val known§known: Int; val made§made: () -> Int }
fun Channel.buffer(): String = \"\"
fun Channel.known§function(): String = \"\"
fun use(c: Channel) { c.buffer§?(); c.buffer§value; c.known§function(); c.made§made() }";
    check(&[("src/A.kt", text)]);
}

#[test]
fn a_safe_cast_says_something_only_where_it_worked() {
    let text = "package p
open class Call { open val name§call = 1 }
class Routing : Call() { override val name§routing = 2; val route§route = 1 }
fun plain(call: Call) { val r = (call as? Routing)?.route§route; call.name§call }
fun left(call: Call) { call as? Routing ?: return; call.name§routing }
fun compared(call: Call) { if ((call as? Routing) != null) call.name§routing else call.name§call }
fun cast(call: Call) { call as Routing; call.name§routing }";
    check(&[("src/A.kt", text)]);
}

#[test]
fn main_code_does_not_see_its_tests() {
    let main = "package q
fun f§main(x: Any) = 1
fun g() = f§main(\"\")";
    let test = "package q
fun f§test(x: String) = 2
fun h() = f§test(\"\")";
    let benchmark = "package q; class Speed { Helper§helper of; }";
    let helper = "package q; class Helper§helper { }";
    check(&[
        ("a/src/main/kotlin/q/A.kt", main),
        ("a/src/test/kotlin/q/T.kt", test),
        ("tests/benchmark/q/Speed.java", benchmark),
        ("tests/test/q/Helper.java", helper),
    ]);
}

#[test]
fn a_platform_does_not_see_another_one() {
    let common = "package q
fun here§here() = 1
fun f() { only§?(); here§here() }";
    let jvm = "package q
fun only§jvm() = 1
fun t() { only§jvm(); here§here() }";
    let js = "package q
fun only§js() = 1
fun t() { only§js(); here§here() }";
    let layouts = [
        ("commonMain/kotlin", "jvmMain/kotlin", "jsMain/kotlin"),
        ("common/src", "jvm/src", "js/src"),
    ];
    for (one, two, three) in layouts {
        let path = |set: &str, name: &str| {
            format!("m/src/{set}/q/{name}.kt").replace("m/src/j", "m/src/j")
        };
        let paths = [path(one, "A"), path(two, "B"), path(three, "C")];
        check(&[(&paths[0], common), (&paths[1], jvm), (&paths[2], js)]);
    }
}

#[test]
fn what_lombok_makes_can_be_meant_instead_of_what_is_written() {
    let user = "package p;
@lombok.Data class User { final int id; User(String text) { this§?(1); } User(int a, int b) { id = a; } }";
    let made = "package p;
import lombok.*;
@AllArgsConstructor(staticName = \"of\") class Made { int one; static Made of(String text) { return null; } }
class Base { int getSize§base() { return 1; } int getOther§other() { return 1; } }
class Below extends Base { @Getter int size; }";
    let using = "package p;
class Main {
  Object u = new User§?(1); Object m = Made.of§?(1);
  void f(Base base, Below below) {
    base.getSize§base(); below.getSize§?(); below.getOther§other();
  }
}";
    check(&[
        ("src/User.java", user),
        ("src/Made.java", made),
        ("src/Main.java", using),
    ]);
}

#[test]
fn type_arguments_fit_only_as_far_as_the_types_say() {
    let java = "package p;
import java.util.*;
class A {} class B extends A {}
class Main {
  void f(List<A> a) {} void f(Object a) {}
  void g§gWild(List<? extends A> a) {} void g(Object a) {}
  void h§hOwn(Collection<B> a) {} void h(Object a) {}
  void k§kUp(List<? super B> a) {} void k(Object a) {}
  void t(List<B> bs, List<A> as) { f§?(bs); g§gWild(bs); h§hOwn(bs); k§kUp(as); }
}";
    let kotlin = "package q
open class A; class B : A()
class Box<T>(val t: T); class Out<out T>(val t: T)
fun f(x: Box<A>) = 1
fun f(x: Any) = 1
fun g§gOut(x: Out<A>) = 1
fun g(x: Any) = 1
fun h§hUse(x: Box<out A>) = 1
fun h(x: Any) = 1
fun k§kList(x: List<A>) = 1
fun k(x: Any) = 1
fun m(x: MutableList<A>) = 1
fun m(x: Any) = 1
fun t(box: Box<B>, out: Out<B>, list: MutableList<B>) {
  f§?(box); g§gOut(out); h§hUse(box); k§kList(list); m§?(list)
}";
    check(&[("src/p/Main.java", java), ("src/q/A.kt", kotlin)]);
}

#[test]
fn a_class_that_is_generated_into_a_package_can_be_anything() {
    let shape = "package lib; public class Shape { }";
    let other = "package gen; public class Other { }";
    let main = "package p;
import gen.AutoShape;
import other.lib.Foreign;
import lib.Shape;
class Main {
  static void f§any(Object o) { }
  static void f(Shape s) { }
  void t() { f§?(new AutoShape§?()); f§any(\"\"); }
}";
    check(&[
        ("src/lib/Shape.java", shape),
        ("src/gen/Other.java", other),
        ("src/p/Main.java", main),
    ]);
}

#[test]
fn a_value_that_can_be_null_needs_an_extension_that_takes_null() {
    let text = "package p
class A
fun A.f§value() = 1
fun Any?.f§null() = 2
fun t(some: A?, a: A) { some.f§null(); a.f§value(); if (some != null) some.f§value() }";
    check(&[("src/A.kt", text)]);
}

#[test]
fn what_takes_a_function_as_it_is_comes_first() {
    let java = "package p;
import java.util.function.*;
public class J {
  public void a§javaMade(Predicate<J> z) {} public <T> T a(T y) { return y; }
  public void b§javaRun(Runnable z) {} public void b(Object y) {}
}";
    let kotlin = "package p
class A { fun size() = 1; fun nothing() {} }
fun size(a: A): Int = 1
fun made(a: Runnable) {}
fun made§any(a: Any) {}
fun lost§lostAny(a: Any) {}
fun lost§lostUnit(a: (A) -> Unit) {}
fun many(vararg a: () -> Int) {}
fun many§one(a: (A) -> Unit) {}
fun t(j: J, run: () -> Unit) {
  j.a§javaMade { true }; j.b§javaRun { }; j.b§javaRun(run); made§any(run)
  lost§lostAny(::size); lost§lostAny(A::size); lost§lostUnit(A::nothing); many§one { it }
}";
    check(&[("src/J.java", java), ("src/A.kt", kotlin)]);
}

#[test]
fn a_reference_needs_an_object_that_is_not_null() {
    let text = "package p
class Near { val c§near = 1 }
open class Far(val c§far: String) {
  fun Near.a(): Any = run(::c§near)
  fun Near?.b(): Any = run(::c§?)
}";
    check(&[("src/A.kt", text)]);
}

#[test]
fn an_assignment_has_the_type_of_what_it_changes() {
    let text = "package p;
import java.util.concurrent.Callable;
class A {
  int size; boolean is;
  void f§int(int x) { } void f(boolean x) { } void f(Object x) { }
  void g(Callable<A> x) { } <T> void g(Callable<T>... x) { }
  <T extends Comparable<T>> void h§closer(T... x) { } void h(Object... x) { }
  void t() { f§int(size = 1); g§?(is ? () -> 1 : () -> 2); h§closer(); }
}";
    check(&[("src/A.java", text)]);
}

#[test]
fn a_property_is_not_what_its_own_value_calls() {
    let text = "package p
import org.lib.Table
import org.lib.make
fun text§function(name: String) = 1
object Users : Table() {
  val name = name§?(\"\")
  val made§users = make()
  val block§block: () -> Int = { 1 }
  fun t() { name§?(1); made§?(); block§block(); made§users }
}
class Plain {
  val text = text§function(\"\")
  val made§plain = make()
  fun t() { made§plain() }
}
fun t(p: Plain) { p.made§plain(); Users.made§?() }";
    check(&[("src/A.kt", text)]);
}

#[test]
fn an_escape_can_be_a_part_of_a_name() {
    let escaped =
        r"package \u0061; class Tool { void \u0066(int b) {} void f(long c) {} void text() {} }";
    let text = r#"package a; class Text§text { String mark§mark = "\u0041\\u0066";
  // \u0061 is no name here
  void use(Tool§? tool) { tool.f§?(1); mark§mark.length§-(); } }"#;
    let files = [("a/Tool.java", escaped), ("a/Text.java", text)];
    check_unfinished(&files, 1);
}

#[test]
fn a_platform_can_have_more_than_is_known_while_somebody_edits_it() {
    let sink = "package p
expect interface Sink§sink { fun flush§flush(); fun close§close() }";
    let common = "package p
expect interface Buffered§buffered : Sink§sink { override fun flush§flush() }";
    let native = "package p
actual interface Buffered : Sink§sink { fun nothing() }";
    // The incomplete JVM `Buffered` may override `Sink.close`.
    let others = "package p
actual interface Sink { actual fun flush(); actual fun close() }";
    let jvm = "package p
fun use(b: Buffered§buffered) { b.flush§flush(); b.close§?(); b.more§?() }";
    let unfinished = "package p /* Buffered { flush close more }";
    let files = [
        ("src/commonMain/kotlin/p/Sink.kt", sink),
        ("src/commonMain/kotlin/p/Buffered.kt", common),
        ("src/nonAppleMain/kotlin/p/Sink.kt", others),
        ("src/nativeMain/kotlin/p/Buffered.kt", native),
        ("src/jvmMain/kotlin/p/Buffered.kt", unfinished),
        ("src/jvmMain/kotlin/p/Use.kt", jvm),
    ];
    check_unfinished(&files, 1);

    let native = "package p
actual interface Buffered§buffered : Sink§sink { fun nothing() }
fun use(b: Buffered§buffered) { b.flush§?() }";
    let files = [
        ("src/commonMain/kotlin/p/Sink.kt", sink),
        (
            "src/commonMain/kotlin/p/Buffered.kt",
            "package p /* Buffered",
        ),
        ("src/nativeMain/kotlin/p/Buffered.kt", native),
    ];
    check_unfinished(&files, 1);
}

#[test]
fn only_what_nothing_here_declares_is_from_outside() {
    let table = "package data.idn\nclass Table§table(val rows§rows: Int)";
    let kotlin = "package data§_.idn§_
import data§_.idn§_.Table§table as Rows§table
import data§_.idn§_.BuildConfig§?
import org§-.junit§-.Timeout§-
import data§_.idn§_.find§find as search§find
fun find§find(name: String): Table§table? = null
fun use(all: List<Rows§table>) {
  all.size§-; all.forEach§- each@§_ { if (it§_.rows§rows > 1) return@each§_ }
  data§_.idn§_.Table§table(1); Timeout§-(); GENERATED§-.rows§?; TODO().rows§?
  search§find(\"\")?.rows§rows; unknown().search§?()
}";
    // `@Timeout` uses the import, but `Timeout()` could refer to the test package's class.
    let timeout = "package data.idn\nimport org.junit.Rule\nimport org.junit.Timeout
@Timeout§-(5) fun test() { Timeout§?() }";
    let java = "package app§_;
import data§_.idn§_.Table§table;
class Use {
  class Shop§shop<T> {}
  Object make() { return new Use().new Shop§shop<Table§table>() {}; }
  void run(Later§? later, String§- text) { later.go§-(); text.isEmpty§-(); }
}";
    check(&[
        ("src/main/kotlin/data/idn/Table.kt", table),
        ("src/main/kotlin/data/idn/Use.kt", kotlin),
        (
            "src/test/kotlin/data/idn/Timeout.kt",
            "package data.idn\nclass Timeout",
        ),
        ("src/test/kotlin/data/idn/Test.kt", timeout),
        ("src/main/java/app/Use.java", java),
        (
            "src/main/java/other/Later.java",
            "package other; class Later {}",
        ),
    ]);
}

#[test]
fn a_file_that_does_not_say_its_package_hides_only_what_it_can_have() {
    let broken = "packate com.example;\nclass Adapter { static final = com.lib.Reader; }";
    let reader =
        "package com.lib; public class Reader§reader { Adapter§? own; Writer§writer other; }";
    let main = "package app; import com§_.lib§_.Reader§?; import com§_.lib§_.Writer§writer;
class Main { Reader§? reader; Writer§writer writer; }";
    let files = [
        ("test/src/main/java/com/example/Adapter.java", broken),
        ("lib/src/main/java/com/lib/Reader.java", reader),
        (
            "lib/src/main/java/com/lib/Writer.java",
            "package com.lib; public class Writer§writer { Reader§reader same; }",
        ),
        ("app/src/main/java/app/Main.java", main),
    ];
    check_unfinished(&files, 1);
}

#[test]
fn what_somebody_edits_is_not_from_outside() {
    let known = "package p; public class Known§known { public void start§start() {} }";
    let half = "package p; public class Half§half { int size; int hashCode( { } String toString( }";
    let unread = "package p; public class Unread { class Inner {} void go() { ";
    let calls = "package p\nfun call() {}\noperator fun Any.invoke() { ( }";
    let cut = "package p
class Cut {
  private class Part(size:

  companion object { fun make() = 1 }
}
object Lost { val x = foo(";
    let java = "package q; import p§_.Half§half; import p§_.Unread§?;
class Use extends Unread§? {
  Inner§? inner; String§- text;
  void f(Half§half half) { half.toString§?(); half.size§?; new Object§-().toString§-(); }
  Object lost = p.Lost§?.INSTANCE§?;
}";
    let kotlin = "package q
import p§_.Half§half
import p§_.Half§half.size§?
import p§_.Known§known
import p§_.invoke§?
class Own§own { val size§size = 1 }
fun use(known: Known§known, half: Half§half, own: Own§own) {
  val local = known; local§?(); known.start§start(); half.hashCode§?(); own.hashCode§-(); own.size§size
  p.Cut.make§?()
}";
    let files = [
        ("a/src/main/java/p/Known.java", known),
        ("a/src/main/java/p/Half.java", half),
        ("a/src/main/java/p/Unread.java", unread),
        ("a/src/main/kotlin/p/Calls.kt", calls),
        ("a/src/main/kotlin/p/Cut.kt", cut),
        ("b/src/main/java/q/Use.java", java),
        ("b/src/main/kotlin/q/Use.kt", kotlin),
    ];
    check_unfinished(&files, 3);
}

#[test]
fn an_enum_can_have_functions_named_like_those_of_all_enums() {
    let kotlin = "package p
enum class E { A; fun f() { valueOf§-(\"A\"); valueOf§int(1); values§-() }
  companion object { fun valueOf§int(i: Int) = A; fun values§one(i: Int) = 1 } }
enum class H { A; companion object }
fun H.Companion.valueOf§extended(i: Int) = 7
enum class P { A }
fun f(s: String, a: Any) {
  E.valueOf§int(1); E.valueOf§-(s); E.valueOf§-(value = s); E.valueOf§int(i = 1); E.valueOf§?(a as T)
  E.values§-(); E.values§one(1); H.valueOf§extended(1); H.valueOf§-(s); P.valueOf§-(s)
  listOf(1).map(E::valueOf§?); listOf(s).map(P::valueOf§-)
}";
    let java = "package q;
enum J { A { void g() { valueOf§-(\"A\"); valueOf§int(1); } }, B;
  static J valueOf§int(int i) { return A; }
  static J valueOf§object(Object o) { return A; }
  void g() { valueOf§-(\"A\"); valueOf§int(2); valueOf§object(this); values§-(); }
}
class Use { void f(String s) { J.valueOf§-(s); J.valueOf§int(3); J.valueOf§object(this); J.values§-(); } }";
    check(&[("src/A.kt", kotlin), ("src/q/J.java", java)]);
}

#[test]
fn what_data_classes_and_records_have_competes_with_what_they_declare() {
    let kotlin = "package p
data class D(val a: Int, val b: String = \"\") { fun copy§any(a: Any) = 1; fun copy§none() = 2 }
data class B(val a: Int)
fun B.copy(a: Int) = 3
fun B.copy§text(a: String) = 4
fun B.component1() = 5
fun f(d: D, b: B) {
  d.copy§any(\"x\"); d.copy§none(); d.copy§?(1); d.copy§-(b = \"z\"); with(d) { copy§?(2); copy§none() }
  b.copy§-(1); b.copy§text(\"s\"); b.copy§-(); b.component1§-(); d.component1§-()
}";
    let java = "package q;
import java.util.function.Function;
record R(Object a§a, int b§b) {
  static Object a§other(int x) { return x; }
  int c§c() { return b§b; }
  void f(R r) {
    Function<R, Object> g = R::a§a; g = R::b§b; g = R::c§c;
    Function<Integer, Object> h = R::a§?;
    java.util.function.Supplier<Object> s = r::b§b;
  }
}
record W(int size) {
  public int size§written() { return size; }
  void f() { Function<W, Object> g = W::size§written; }
}";
    check(&[("src/A.kt", kotlin), ("src/q/R.java", java)]);
}

#[test]
fn kotlin_does_not_call_what_is_hidden() {
    let text = "package p
@Deprecated(\"x\", level = DeprecationLevel.HIDDEN) fun f(a: Int) = 1
fun f§f(a: Int, b: Int = 2) = 2
class C {
  @Deprecated(level = DeprecationLevel.HIDDEN, message = \"x\") fun g(a: Int) = 1
  fun g§g(a: Int, b: Int = 2) = 2
}
data class D(val a: Int, val b: Int) {
  @Deprecated(level = DeprecationLevel.HIDDEN, message = \"x\") fun copy(a: Int = this.a) = D(a, b)
}
@Deprecated(level = DeprecationLevel.WARNING, message = \"HIDDEN\") fun w§w(a: Int) = 1
fun w(a: Int, b: Int = 2) = 2
fun use(c: C, d: D) { f§f(1); c.g§g(1); d.copy§-(a = 2); w§w(1) }";
    check(&[("src/A.kt", text)]);
}

#[test]
fn kotlin_calls_some_functions_only_if_nothing_else_fits() {
    let text = "package p
@kotlin.internal.LowPriorityInOverloadResolution fun f(a: Int) = 1
fun f§any(a: Any) = 2
@kotlin.internal.LowPriorityInOverloadResolution fun only§only(a: Int) = 1
open class Ex<T>
@kotlin.internal.LowPriorityInOverloadResolution infix fun <T> Ex<T>.eq§value(t: T) = 1
infix fun <T> Ex<T>.eq§ex(o: Ex<T>) = 2
class K {
  @kotlin.internal.LowPriorityInOverloadResolution fun h(a: Int) = 1
  @kotlin.internal.LowPriorityInOverloadResolution fun i§i(a: Int) = 1
}
fun K.h(a: Int) = 3
fun use(k: K, c: Ex<Int>) { f§any(1); only§only(1); c eq§value 1; c eq§ex c; k.h§?(1); k.i§i(1) }";
    check(&[("src/A.kt", text)]);
}

#[test]
fn a_receiver_has_to_fit_what_type_parameters_extend() {
    let text = "package p
open class Id<T>
class Col<T>
@kotlin.internal.LowPriorityInOverloadResolution infix fun <T> Col<T>.eq§value(t: T) = 1
infix fun <T : Any, E : Id<T>?, V : T?> Col<E>.eq§id(t: V) = 2
fun <T : Number> List<T>.sum§numbers() = 1
fun Any.sum§any() = 2
interface Cmp<in T>
fun <T : Number> Cmp<T>.x() = 1
fun Any.x§any() = 2
fun <T : Number> Col<T>.y§y() = 1
fun <T : Number> Col<T>.z() = 1
fun Any.z() = 2
fun use(s: Col<String>, i: Col<Id<Int>>, id: Id<Int>, a: Cmp<Any>, c: Col<lib.Num>) {
  c.y§y(); c.z§?()
  s eq§value \"a\"; i eq§id 1; i eq§? id
  listOf(\"a\").sum§any(); listOf(1).sum§numbers(); a.x§?(); 1.x§any()
}";
    check(&[("src/A.kt", text)]);
}

#[test]
fn what_any_does_not_have_says_that_the_type_is_another_one() {
    let text = "package p
class Foo { fun bar§bar() = 1; val prop = 2; fun toString§string() = 3 }
fun foo() = Foo()
fun use(any: Any) {
  var y: Any = 1
  y = Foo()
  y.bar§bar()
  try { y = foo() } catch (e: Exception) { y.bar§?(); y.prop§?; y::bar§? }
  any.hashCode§-(); any.nobody§-(); any::hashCode§-
}
fun <T> of(t: T) { t.bar§?() }
fun <T : lib.Bar> of(t: T) { t.bar§-() }";
    check(&[("src/A.kt", text)]);
}

#[test]
fn arguments_for_a_class_that_is_open_are_open_too() {
    let broken = "package p
open class Body(delegate: Int)
fun log() {
  if (
}
class Other { val x = 1";
    let text = "package p
class Mine { val delegate = 1 }
val a = object : Body§?(delegate§? = 1) {}
class B : Body§? { constructor() : super§?(delegate§? = 2) }
val c = object : lib.Body§-(delegate§- = 3) {}
class D : lib.Body§- { constructor() : super§-(delegate§- = 4) }";
    check_unfinished(&[("src/Broken.kt", broken), ("src/A.kt", text)], 1);
}

#[test]
fn a_class_that_another_one_does_not_have_is_no_type_of_a_library() {
    let kotlin = "package p
class Json { interface Factory }
class B {
  fun add§json(f: Json.Factory) = 1
  fun add§any(a: Any) = 2
}
fun make(): Json.Fac§? = TODO()
fun library(): x.Json.Fac§- = TODO()
fun use(b: B) { b.add§?(make()); b.add§any(library()) }";
    let java = "package q;
class Own { static class Factory {} }
class Map extends java.util.HashMap<String, String> {}
class C {
  void add§json(Own.Factory f) {}
  void add§any(Object o) {}
  void use(Own.Fac§? a, Own.Factory b, Map.SimpleEntry§- c) { add§?(a); add§json(b); add§any(c); }
}";
    check(&[("src/A.kt", kotlin), ("src/q/C.java", java)]);
}

#[test]
fn what_something_unknown_could_have_is_not_from_outside() {
    let kotlin = "package p
import lib.assertThat
data class Tab(val id: Int, val history: String)
class Helper { val String.dump: Int get() = 1; var Int.size: Int get() = 1; set(v) {} }
class Mine {
  fun has() { assertThat§?(lib.size()); assertThat§-(1); assertThat§mine(this) }
  companion object { fun assertThat§mine(actual: Mine) = 1 }
}
fun use(style: lib.Style) {
  lib.make().copy§-(history§? = 1, nobody§- = 2)
  style.copy§-(history§- = 1)
  lib.around<Helper> { \"42\".dump§?; 1.size§? = 2; 1.nobody§- }
}";
    // With the missing comma and long Javadoc, the parser nests `STRING` inside `D`.
    let policy = "package q;
/** What to do with it. */
public enum Policy {
  /** The first one. */
  D
  /**
   * Serializes a long value as a quoted string. For example, assume an object has a long field
   * <p>A {@code null} value is serialized as {@link JsonNull}.
   */
  STRING() {
    TypeAdapter<Number> typeAdapter() {
    }
  };
  /** Returns the corresponding {@link TypeAdapter} for this policy. */
}";
    let java = "package q;
class C { Policy a = Policy.STRING§?; }";
    let files = [
        ("src/A.kt", kotlin),
        ("src/q/Policy.java", policy),
        ("src/q/C.java", java),
    ];
    check(&files);
}

#[test]
fn an_operator_on_a_number_can_be_a_function_of_the_project() {
    let text = "package p
import kotlin.experimental.and
class Unit2 { fun go§own() = 1 }
fun Int.go§number() = 2
fun Byte.go§byte() = 3
fun IntRange.go§range() = 4
operator fun Int.times§times(v: Unit2): Unit2 = v
operator fun Int.rangeTo§to(v: Unit2): Unit2 = v
fun use(v: Unit2, b: Byte) {
  (3 *§times v).go§own(); (3 * 4).go§number()
  (3 ..§to v).go§own(); (3 .. 4).go§range(); (3 until b).go§range()
  (b and b).go§byte()
  (3 * lib.make()).go§?()
}";
    check(&[("src/A.kt", text)]);
}

#[test]
fn what_an_unknown_function_returns_is_not_the_value_in_front() {
    let known = "package p\nfun <A, B> Pair<A, B>.both§both() = 1";
    let shadow = "package p\nfun use() { (1 to 2).both§both(); (1 with§- 2).both§?() }";
    // The missing closing brace of `path` obscures the class member `write`.
    let half = "package p
class Half(val a: Int) {
  fun path(): String {
    return

  fun write(out: String) = 1
}";
    let import = "package p
import lib.write
import lib.other
fun Half§?.go() { lib.make().use(::write§?); write§?(1); other§-(1) }
fun whole() { lib.make().use(::write§-) }";
    let files = [
        ("src/Known.kt", known),
        ("src/Use.kt", shadow),
        ("src/Half.kt", half),
        ("src/Import.kt", import),
    ];
    check_unfinished(&files, 1);
}

#[test]
fn a_text_without_an_end_does_not_hide_the_next_method() {
    let watch = "package p;
public class Watch {
  int state;
  long first() {
    if (state != 1) {
      throw new IllegalStateException(\"must be split

  public String next() {
    if (state != 2) {
      throw new IllegalStateException(\"has not been split.\");
    }
    return \"\";
  }
}";
    let java = "package p;
class Use { void f(Watch w) { w.next§?(); w.nobody§-(); } }";
    let files = [("src/p/Watch.java", watch), ("src/p/Use.java", java)];
    check_unfinished(&files, 1);
}

#[test]
fn a_class_of_a_library_has_what_an_interface_declares_again() {
    let java = "package p;
import java.util.*;
interface Bi<K, V> extends Map<K, V> {
  void putAll§bi(Map<? extends K, ? extends V> map);
  V force§force(K key);
}
class Hash<K, V> extends AbstractMap<K, V> implements Bi<K, V> {
  public Set<Map.Entry<K, V>> entrySet() { return null; }
  public V force§hash(K key) { return null; }
}
interface Row<E> extends List<E> { int size§row(); }
class Rows<E> extends ArrayList<E> implements Row<E> {}
abstract class Part<E> extends AbstractList<E> implements Row<E> {}
class Use {
  void f(Hash<String, String> h, Bi<String, String> b, Rows<String> r, Part<String> p, Row<String> w) {
    h.putAll§-(b); b.putAll§bi(h); h.force§hash(null); b.force§force(null);
    r.size§-(); p.size§?(); w.size§row();
  }
}";
    let kotlin = "package q
interface Sized<E> : MutableCollection<E> {
  override val size§size: Int
  override fun clear§clear()
  fun only§only()
}
open class All : ArrayList<String>(), Sized<String> {
  override fun only§all() { clear§-(); super.clear§-() }
}
class By(c: Sized<String>) : Sized<String> by c
interface First : java.io.Serializable { fun go() }
interface Next : First { override fun go§next() {} }
class Both : ArrayList<String>(), Next
fun f(a: All, b: By, s: Sized<String>, l: ArrayList<String>) {
  Both().go§next()
  a.size§-; a.clear§-(); a.only§all()
  b.size§size; b.clear§clear(); s.size§size
  if (l is Sized<*>) l.clear§clear()
}";
    check(&[("src/p/Use.java", java), ("src/q/Use.kt", kotlin)]);
}

#[test]
fn a_method_overrides_what_every_class_above_declares() {
    let java = "package p;
import java.util.*;
interface Row<E> extends Collection<E> { int size(); void only(); }
interface Wide<E> extends Row<E> { int size(); }
class Rows<E> extends ArrayList<E> implements Wide<E> {
  public int size() { return 1; }
  public void only() {}
  public void own() {}
}";
    let kotlin = "package p
abstract class More : AbstractMutableList<Int>(), Row<Int> {
  override fun clear() {}
  override fun only() {}
}";
    let texts = [("src/p/Row.java", java), ("src/p/More.kt", kotlin)];
    let texts = texts.map(|(path, text)| (path.to_owned(), text.to_owned()));
    let run = run(&Jvm, &Texts::from(texts), None);
    let mut found = BTreeSet::new();
    for document in run.documents.values() {
        let symbol = |number: u32| {
            let symbol = &document.symbols[number as usize];
            symbol.rsplit('/').next().unwrap_or_default().to_owned()
        };
        for declaration in &document.declarations {
            let above = declaration.implements.iter();
            found.extend(above.map(|above| (symbol(declaration.symbol), symbol(*above))));
        }
    }
    let wanted = [
        ("More#", "Row#"),
        ("More#only().", "Row#only()."),
        ("Rows#", "Row#"),
        ("Rows#", "Wide#"),
        ("Rows#only().", "Row#only()."),
        ("Rows#size().", "Row#size()."),
        ("Rows#size().", "Wide#size()."),
        ("Wide#", "Row#"),
        ("Wide#size().", "Row#size()."),
    ];
    let wanted = wanted.map(|(one, above)| (one.to_owned(), above.to_owned()));
    assert_eq!(found, BTreeSet::from(wanted));
}

#[test]
fn android_callback_overloads_link_to_separate_java_methods() {
    let java = "package android.app;
public interface Listener {
  abstract class Stub extends android.os.Binder implements Listener {}
  void moved(int id);
  void moved(ActivityManager.RunningTaskInfo info);
}";
    let kotlin = "package screen
import android.app.ActivityManager
import android.app.Listener
object Observer : Listener.Stub() {
  override fun moved(info: ActivityManager.RunningTaskInfo) {}
  override fun moved(id: Int) {}
}";
    let texts = [("Listener.java", java), ("Observer.kt", kotlin)];
    let texts = texts.map(|(path, text)| (path.to_owned(), text.to_owned()));
    let run = run(&Jvm, &Texts::from(texts), None);
    let listener = &run.documents["Listener.java"];
    let observer = &run.documents["Observer.kt"];
    let expected = listener.declarations.iter().filter(|d| d.name == "moved");
    let actual = observer.declarations.iter().filter(|d| d.name == "moved");
    let expected: Vec<_> = expected
        .map(|d| &listener.symbols[d.symbol as usize])
        .collect();
    let actual: Vec<_> = actual
        .map(|d| {
            assert_eq!(d.implements.len(), 1);
            &observer.symbols[d.implements[0] as usize]
        })
        .collect();
    assert_eq!(expected.len(), 2);
    assert_eq!(actual, [expected[1], expected[0]]);
}

#[test]
fn android_application_context_selects_the_private_kotlin_overload() {
    let kotlin = "package app
import android.content.Context
import outside.Component
object Services : Component {
  private val context: Context by inject()
  @JvmStatic fun update§one(context: Context) {
    val appContext = context.applicationContext§-
    val enabled = accounts.size > 0
    update§two(appContext, enabled)
  }
  fun update§zero() { update§one(context) }
  private fun update§two(context: Context, enabled: Boolean) {}
  fun other(source: outside.Source) {
    update§?(source.applicationContext, true)
    update§?(context.applicationContext, 1)
  }
}
fun use(context: Context) { Services.update§one(context); Services.update§zero() }";
    check(&[("app/Services.kt", kotlin)]);
}

#[test]
fn a_parcelable_has_no_hidden_overloads_of_a_project_method() {
    let kotlin = "package app
import android.os.Parcelable
import kotlinx.parcelize.Parcelize
import outside.Decoder
class Message
@Parcelize data class Rule(val id: Int) : Parcelable {
  fun accepts§rule(msg: Message?) = true
}
class Other { fun accepts(msg: Message) = false }
class Custom : outside.Base() { fun accepts(msg: Message?) = true }
fun run(decoder: Decoder, custom: Custom) {
  val msg = decoder.read(Message::class.java)
  val rules: List<Rule> = decoder.rules()
  for (rule in rules) {
    if (rule.accepts§rule(msg)) break
  }
  decoder.read(Rule::class.java).accepts§?(Message())
  custom.accepts§?(msg)
}
fun overloaded(rule: Rule, decoder: Decoder) {
  fun Rule.accepts§text(text: String) = false
  rule.accepts§?(decoder.read(Message::class.java))
  rule.accepts§rule(Message())
  rule.accepts§text(\"text\")
}";
    let imported = "package app
import outside.accepts
fun use(rule: Rule, decoder: outside.Decoder) {
  rule.accepts§?(decoder.read(Message::class.java))
  rule.accepts§rule(Message())
}";
    check(&[("app/Rules.kt", kotlin), ("app/Use.kt", imported)]);
}

#[test]
fn kotlin_links_each_binder_factory_to_its_own_java_stub() {
    let display = "package android.view;
import android.os.Binder;
import android.os.IBinder;
import android.os.IInterface;
public interface IDisplay§display extends IInterface {
  abstract class Stub§displayStub extends Binder implements IDisplay {
    public static IDisplay asInterface§displayFactory(IBinder obj) { return null; }
  }
  void refresh§refresh();
}";
    // The project also declares types in android.os, alongside the platform classes.
    let user = "package android.os;
public interface IUser§user extends IInterface {
  abstract class Stub§userStub extends Binder implements IUser {
    public static IUser asInterface§userFactory(IBinder obj) { return null; }
  }
}";
    let kotlin = "package app
import android.os.IUser
import android.view.IDisplay
import outside.Services
class Screen {
  val display by lazy {
    IDisplay§display.Stub§displayStub.asInterface§displayFactory(requireNotNull(Services.display()))
  }
  val user: IUser =
    IUser§user.Stub§userStub.asInterface§userFactory(requireNotNull(Services.user()))
  fun draw() = display.refresh§refresh()
}";
    check(&[
        ("android/view/IDisplay.java", display),
        ("android/os/IUser.java", user),
        ("app/Screen.kt", kotlin),
    ]);
}

#[test]
fn lazy_in_a_service_with_an_external_stub_preserves_the_java_factory_result() {
    let manager = "package api;
import android.os.IBinder;
public interface Manager extends android.os.IInterface {
  abstract class Stub extends android.os.Binder implements Manager {
    public static Manager asInterface§factory(IBinder binder) { return null; }
  }
  IBinder getWindowToken§pair(int windowId, int userId);
}";
    let handle = "package api;
public class InputWindowHandle {
  public android.os.IBinder getWindowToken§getter() { return null; }
}";
    let kotlin = "package app
import api.Manager
import api.InputWindowHandle
import generated.IUserService
class Service : IUserService.Stub() {
  private val manager§manager by lazy {
    Manager.Stub.asInterface§factory(
      requireNotNull(outside.binder()),
    )
  }
  fun check(windowId: Int, userId: Int, handle: InputWindowHandle): Boolean {
    val token = manager§manager.getWindowToken§pair(windowId, userId) ?: return false
    return token == handle.windowToken§getter
  }
}";
    let unknown = "package app
import api.Manager
import outside.lazy
import outside.custom
class Unknown : outside.Base() {
  val first by lazy { Manager.Stub.asInterface(null) }
  val second by custom { Manager.Stub.asInterface(null) }
  fun check() {
    first.getWindowToken§?(1, 2)
    second.getWindowToken§?(1, 2)
  }
}";
    check(&[
        ("api/Manager.java", manager),
        ("api/InputWindowHandle.java", handle),
        ("app/Service.kt", kotlin),
        ("app/Unknown.kt", unknown),
    ]);
}

#[test]
fn a_shadowed_lazy_uses_get_value_instead_of_the_lambda_result() {
    let kotlin = "package app
class Manager { fun token() {} }
class Other { fun token§other() {} }
class Delegate {
  operator fun getValue(ref: Any?, property: kotlin.reflect.KProperty<*>): Other = Other()
}
class Service : outside.Base() {
  fun lazy§own(init: () -> Manager): Delegate = Delegate()
  private val manager by lazy§own { Manager() }
  fun check() = manager.token§other()
}";
    check(&[("app/Service.kt", kotlin)]);
}

#[test]
fn a_cast_to_a_class_that_cannot_be_read_leaves_the_members_open() {
    let known = "package p\ninterface One { fun go() }\ninterface Two { fun go() }";
    let half = "package p\nclass Half : Two { fun go( }";
    let kotlin = "package p
fun use(a: Any) {
  if (a is One && a is Half) a.go§?()
  if (a is Half && a is One) a.go§?()
}";
    let files = [
        ("src/Known.kt", known),
        ("src/Half.kt", half),
        ("src/Use.kt", kotlin),
    ];
    check(&files);
}

#[test]
fn an_extension_of_something_from_outside_is_not_from_outside() {
    let extensions = "package p.ui
import libx.Media
import libx.Theme
val Theme.spacing§spacing: Int get() = 1
val Theme.Icons.mine§mine: Int get() = 1
val Media.Companion.json: Int get() = 1
val Any.tag§tag: Int get() = 1
fun Any.right§right() {}
fun Unit.done§done() {}
fun Int.text() {}";
    let kotlin = "package p
import libx.Media
import libx.Theme
import libx.text
import p.ui.done
import p.ui.json
import p.ui.mine
import p.ui.right
import p.ui.spacing
import p.ui.tag
fun use() {
  Theme.spacing§spacing
  Theme.Icons.mine§mine
  Media.json§?
  Theme.colors§-.spacing§?
  Theme.colors§-.height§-
  Theme.text§-()
  Unit.tag§tag
  Unit.right§right()
  Unit.done§done()
  Unit.height§-()
}";
    check(&[("src/p/ui/Ui.kt", extensions), ("src/p/Use.kt", kotlin)]);
}

#[test]
fn a_function_that_does_not_seem_to_fit_can_still_be_meant() {
    let kotlin = "package p
import libx.library
fun draw(icon: (StringBuilder.() -> Unit)?) {}
fun String.put(icon: (StringBuilder.() -> Unit)?) {}
fun use(n: Int?) {
  library { draw§?(n?.let { { append(\"\") } }) }
  \"\".put§?(n?.let { { append(\"\") } })
  library { other§-(1) }
}";
    check(&[("src/Use.kt", kotlin)]);
}

#[test]
fn a_class_that_two_source_sets_have_is_not_from_outside() {
    let ads = "package p\nclass Ads";
    let kotlin = "package p
import libx.library
fun use() {
  Ads§?()
  library { Ads§?() }
}";
    let files = [
        ("app/src/free/java/p/Ads.kt", ads),
        ("app/src/paid/java/p/Ads.kt", ads),
        ("app/src/main/java/p/Use.kt", kotlin),
    ];
    check(&files);
}

#[test]
fn what_scala_and_groovy_declare_is_not_from_outside() {
    let scala = "package kafka
package cluster

/** Has a leader and nothing else. */
class Partition(val topic: String, `type`: Int) {
  def leader(id: Int) = Map(id -> nothing)
  val (first, second) = (1, 2)
}";
    let groovy = "package build
/* in enum order,
 * a String, and an Integer */
class Task {
  static final LIMIT = 1
  Map<String, ?> options, more
  def run() { }
  public <T> T find(String name) throws Exception { return Integer.valueOf(name) as Long }
}
enum Level implements Runnable {
  LOW, // the first
  HIGH(2)
}";
    let beside = "package build;
class Beside {
  Task§? task;
  Level§? level = Level§?.LOW§?;
  Script§? script;
  String§- text;
  Integer§- number;
  Exception§- failure;
  void use(libx.Other other) {
    other.made().find§?(\"\");
    other.made().getOptions§?();
    other.made().more§?;
    other.made().LIMIT§?;
    other.made().HIGH§?;
    other.made().valueOf§-(\"\");
  }
}";
    let java = "package p;
import build.Task§?;
import kafka.cluster.Partition§?;
import kafka.other.Thing§-;
class Use {
  void use(Partition§? one, Task§? task, Thing§- thing) {
    one.leader§?(1);
    one.topic§?();
    one.type§?();
    one.second§?();
    one.nothing§-();
    task.run§?();
  }
}";
    let files = [
        ("core/kafka/Partition.scala", scala),
        ("build/Task.groovy", groovy),
        ("build/Script.groovy", "package build\nprintln 1"),
        ("build/Beside.java", beside),
        ("src/p/Use.java", java),
    ];
    check(&files);
}

#[test]
fn what_only_lombok_makes_is_not_from_outside() {
    let user = "package p;
import lombok.*;
@Data @Builder @FieldNameConstants
public class User { private String title; }";
    let java = "package q;
import p.User§User;
class Use {
  void use(User§User user) {
    user.getTitle§?();
    user.setTitle§?(\"\");
    User.builder§?().title§?(\"\").build§?();
    User.UserBuilder§? half = null;
    String name = User.Fields§?.title§?;
    user.getOther§-();
  }
}";
    let user = user.replace("class User", "class User§User");
    let order = "package p;
import java.util.List;
import lombok.*;
class Base {
  String label§label() { return null; }
}
@Builder(builderClassName = \"Its*Maker\", setterPrefix = \"with\")
class Order§Order extends Base {
  private String label;
  @Singular private List<String> entries;
  @Singular(\"child\") private List<String> children;
  void use(Order§Order order, libx.Other other) {
    order.label§label();
    Order.ItsOrderMaker§? maker = Order.builder§?();
    maker.withLabel§?(\"\").withEntry§?(\"\").withEntries§?(null).clearEntries§?();
    other.made().withChild§?(\"\");
    other.made().withKid§-(\"\");
  }
}";
    let files = [
        ("src/p/User.java", &*user),
        ("src/p/Order.java", order),
        ("src/q/Use.java", java),
    ];
    check(&files);
}

#[test]
fn java_looks_at_a_list_of_arguments_last() {
    let java = "package p;
class Mine extends libx.Base {
  static void one(libx.Known a) {}
  static void one(Mine... all) {}
  static void two(Object a, libx.Known b) {}
  static void two(Mine a, Mine... all) {}
  static void sure§sure(Object a) {}
  static void sure(Mine... all) {}
  static void use(Mine mine) {
    one§?(mine);
    two§?(mine, mine);
    sure§sure(mine);
  }
}";
    check(&[("src/p/Mine.java", java)]);
}

#[test]
fn a_head_that_cannot_be_read_can_have_type_parameters() {
    let java = "package p;
class Graph<N§N> {
  static <N> Graph<N> copy(Graph<N> graph) { N node = null; return null; }
  static <N> Graph<N> half<N> graph) { N§? node = null; }
  N§N field;
}
class Whole<K§K> {
  class In {{ K§K key; }}
}";
    check(&[("src/p/Graph.java", java)]);
}

#[test]
fn an_actual_class_that_cannot_be_read_can_have_more_functions() {
    let common = "package p
expect abstract class Files { fun list(at: String, deep: Boolean = false): Int }";
    let whole = "package p
actual abstract class Files {
  actual fun list(at: String, deep: Boolean): Int = 1
  fun list§list(at: String): Int = 2
}";
    let kotlin = "package p\nfun use(files: Files) = files.list§list(\"\")";
    let common = ("m/src/commonMain/kotlin/p/Files.kt", common);
    let platform = "m/src/jvmMain/kotlin/p/Files.kt";
    let user = "m/src/jvmMain/kotlin/p/Use.kt";
    check(&[common, (platform, whole), (user, kotlin)]);
    let kotlin = kotlin.replace("§list", "§?");
    let whole = whole.replace("§list", "");
    let halves = [
        whole.replace("Files {", "Files { {"),
        whole.replace("class Files {", "clas Files ( {"),
        whole.replace("package p", "packag val x = e p"),
    ];
    for half in halves {
        check_unfinished(&[common, (platform, &half), (user, &kotlin)], 1);
    }
}

#[test]
fn a_reference_that_is_not_known_can_be_for_any_function_type() {
    let kotlin = "package p
class A { fun size() = 1 }
fun run(a: Runnable) {}
fun <T> run(a: (T) -> Unit) {}
fun only§only(a: () -> Unit) {}
fun use(a: A) {
  run§?(a::size)
  only§only(a::size)
}
class WithCompanion {
  fun <T> choose(a: (T) -> Unit) {}
  companion object { fun choose(a: Runnable) {} }
  fun use(a: A) { choose§?(a::size) }
}";
    check(&[("src/Use.kt", kotlin)]);
}

#[test]
fn a_number_from_numbers_has_no_type_yet() {
    let kotlin = "package p
fun long§long(a: Long) {}
fun long(a: Any?) {}
fun byte(a: Byte) {}
fun byte(a: Any?) {}
fun both(a: Long) {}
fun both§int(a: Int) {}
fun use(is: Boolean, number: Int) {
  long§long(5 * 1000)
  long§long(if (is) 1 else -2)
  both§int(5 * 1000)
  byte§?(5 * 1000)
}";
    let kotlin = kotlin.replace("(is", "(yes").replace("is:", "yes:");
    check(&[("src/Use.kt", &kotlin)]);
}

#[test]
fn the_class_of_an_object_is_that_of_its_type_or_below() {
    let java = "package p;
class A {
  static <T extends A> void one§one(Class<T> a) {}
  static void one§other(Object a) {}
  static <T extends Comparable<T>> void two(Class<T> a) {}
  static void two(Object a) {}
  void use(A a, String text) {
    one§one(a.getClass());
    one§one(getClass());
    one§other(text.getClass());
    two§?(text.getClass());
  }
}";
    check(&[("src/p/A.java", java)]);
}
