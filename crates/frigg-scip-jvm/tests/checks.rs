//! The tests that every builder has to pass, with projects of both languages.

use frigg_scip::check::{self, Texts};
use frigg_scip_jvm::Jvm;

/// A file in which the declarations are nested too deep to be known.
const TOO_DEEP: &str = concat!(
    "package lib;\nclass Deep { int[] a = ",
    include_str!("deep.txt"),
    "; }\n"
);

const JAVA: &[(&str, &[&[&str]])] = &[
    (
        "src/main/java/app/Main.java",
        &[
            &["package app;\n", "package lib;\n"],
            &[
                "import lib.Shape;\n",
                "import lib.*;\n",
                "import other.Shape;\n",
            ],
            &[
                "import lib.Circle;\n",
                "import lib.Outer.Inner;\n",
                "import lib.Outer.*;\n",
            ],
            &[
                "import static lib.Tools.*;\n",
                "import static lib.Tools.make;\n",
            ],
            &[
                "class Main extends Circle {\n",
                "class Main {\n",
                "class Main implements Shape {\n",
            ],
            &["  Shape shape; Circle circle; Inner inner;\n"],
            &["  void run() { shape.grow().size(); circle.grow().size(); this.grow(); size(); }\n"],
            &[
                "  void call() { make(1).size(); make(\"\").grow(); make(shape).side.grow(); LIMIT.size(); }\n",
            ],
            &[
                "  void pass() { Tools.each(it -> it.size()); Tools.<Circle>first(null).grow(); Tools.each(Shape::size); }\n",
            ],
            &[
                "  void many() { var a = new Circle(1); a.side.size(); new Circle(\"\").kind.next().size(); Kind.BIG.next(); }\n",
            ],
            &["  @Override public Circle grow() { return super.grow(); }\n"],
            &[
                "  void inner() { Inner i = new Inner(); i.value.size(); Circle.Inner c = null; c.value.size(); }\n",
            ],
            &[
                "  void rec(Point p) { p.x().size(); if (p instanceof Point(var x, var y)) y.grow(); }\n",
            ],
            &[
                "  void kot() { new Box<>(circle).getItem().size(); UtilKt.twice(circle).size(); Box.Companion.of(1); }\n",
            ],
            &["}\n"],
        ],
    ),
    (
        "src/main/java/lib/Shape.java",
        &[
            &["package lib;\n", "package other;\n"],
            &[
                "public interface Shape {\n",
                "interface Shape {\n",
                "public abstract class Shape {\n",
            ],
            &[
                "  Shape grow();\n",
                "  default Circle grow() { return null; }\n",
            ],
            &["  int size();\n", "  int size(int a);\n"],
            &["  class Inner { public Circle value; }\n"],
            &["}\n"],
        ],
    ),
    (
        "src/main/java/lib/Circle.java",
        &[
            &["package lib;\n"],
            &[
                "public class Circle implements Shape {\n",
                "public class Circle extends Outer {\n",
                "public class Circle {\n",
            ],
            &[
                "  public Shape side;\n",
                "  private Shape side;\n",
                "  public Circle side;\n",
            ],
            &["  public Kind kind;\n"],
            &[
                "  public Circle(int size) {}\n",
                "  protected Circle(int size) {}\n",
            ],
            &[
                "  public Circle(String name) {}\n",
                "  public Circle(Object name) {}\n",
            ],
            &[
                "  public Circle grow() { return this; }\n",
                "  public Shape grow() { return this; }\n",
                "  public static Circle grow() { return null; }\n",
            ],
            &[
                "  public int size() { return 0; }\n",
                "  public Shape size() { return null; }\n",
            ],
            &["}\n"],
            &[
                "enum Kind { SMALL, BIG { Kind next() { return SMALL; } }; Kind next() { return BIG; } int size() { return 1; } }\n",
            ],
            &[
                "record Point(Shape x, Circle y) {}\n",
                "record Point(Circle x, Shape y) { public Circle x() { return x; } }\n",
            ],
        ],
    ),
    (
        "src/main/java/lib/Tools.java",
        &[
            &["package lib;\n"],
            &["public class Tools {\n"],
            &["  public static Circle make(int a) { return null; }\n"],
            &[
                "  public static Shape make(String a) { return null; }\n",
                "  static Shape make(String a) { return null; }\n",
                "  public static Shape make(int b) { return null; }\n",
            ],
            &[
                "  public static Circle make(Object a) { return null; }\n",
                "  public static Circle make(Shape a) { return null; }\n",
            ],
            &[
                "  public static final Circle LIMIT = null;\n",
                "  public static final Shape LIMIT = null;\n",
            ],
            &[
                "  public static void each(Use<Shape> use) {}\n",
                "  public static void each(Use<Circle> use) {}\n",
            ],
            &[
                "  public static <T extends Shape> T first(T a) { return a; }\n",
                "  public static <T> T first(T a) { return a; }\n",
            ],
            &["}\n"],
            &[
                "interface Use<T> { void use(T item); }\n",
                "interface Use<T> { void use(T item); int other(); }\n",
                "interface Use<T> { int use(T item); }\n",
            ],
        ],
    ),
    (
        "src/main/java/lib/Outer.java",
        &[
            &["package lib;\n"],
            &["public class Outer {\n"],
            &[
                "  public static class Inner { public Shape value; }\n",
                "  public static class Inner { public Circle value; }\n",
            ],
            &["  public Shape grow() { return null; }\n"],
            &["}\n"],
        ],
    ),
    (
        "src/main/java/lib/Deep.java",
        &[&[TOO_DEEP, "package lib;\nclass Deep {}\n"]],
    ),
    (
        "src/main/java/lib/Again.java",
        &[
            &["package lib;\n", "package app;\n", "package other;\n"],
            &[
                "class Other {}\n",
                "class Circle { int size; }\n",
                "public class Shape { class Inner {} }\n",
            ],
            &[
                "class Broken extends Circle {\n",
                "class Broken { void broken( {\n",
                "class Broken { /*\n",
            ],
            &["  int size() { return grow().size(); } }\n"],
        ],
    ),
    (
        "src/test/java/app/MainTest.java",
        &[
            &["package app;\n"],
            &[
                "import lib.*;\nimport other.*;\n",
                "import lib.Shape;\nimport other.Shape;\n",
            ],
            &[
                "class MainTest extends Main { void test() { circle.grow(); run(); Broken b = null; b.size(); b.grow(); }\n",
            ],
            &["  Shape made = Tools.make(\"\"); Inner in = made.grow(); }\n"],
        ],
    ),
    (
        "src/main/kotlin/lib/Util.kt",
        &[
            &["package lib\n"],
            &[
                "class Box<T>(val item: T) {\n",
                "class Box<T>(var item: T) {\n",
            ],
            &["  companion object { fun of(a: Int) = Box(a) }\n"],
            &["}\n"],
            &[
                "fun twice(a: Circle) = a.grow()\n",
                "fun twice(a: Shape) = a\n",
                "@JvmName(\"two\") fun twice(a: Circle) = a\n",
                "private fun twice(a: Circle) = a\n",
            ],
        ],
    ),
];

const KOTLIN: &[(&str, &[&[&str]])] = &[
    (
        "src/commonMain/kotlin/app/Main.kt",
        &[
            &["package app\n", "package lib\n"],
            &[
                "import lib.*\n",
                "import lib.Shape\nimport lib.Circle\n",
                "import other.Shape\nimport lib.Circle\n",
            ],
            &[
                "import lib.grow\n",
                "import lib.grow as size\n",
                "import other.grow\n",
            ],
            &[
                "import lib.Tools.make\n",
                "import lib.Circle.Companion.make\n",
            ],
            &[
                "class Main(val shape: Shape) : Circle(1) {\n",
                "class Main(val shape: Shape) : Shape by shape {\n",
                "class Main(val shape: Shape) {\n",
            ],
            &["  fun run() { shape.grow().size; Circle(1).grow().size; this.grow(); size }\n"],
            &[
                "  val made = make(1)\n",
                "  val made by lazy { make(\"\") }\n",
            ],
            &[
                "  fun use() { made.size; made.side.grow(); made.also { it.side }; made.apply { side.grow() } }\n",
            ],
            &[
                "  fun each() { Tools.each { size }; Tools.each { it.size }; listOf(shape).map { it.size }.first().size }\n",
            ],
            &[
                "  fun alias(a: Alias) { a.grow().size; if (a is Circle) a.side.size; (a as? Circle)?.side }\n",
            ],
            &[
                "  fun data(p: Point) { val (x, y) = p; x.size; y.side; p.copy(x = x).y.side; p + p; p[1].size }\n",
            ],
            &[
                "  fun kind(k: Kind) = when (k) { Kind.BIG -> k.next(); else -> Kind.valueOf(\"\") }.next()\n",
            ],
            &["  override fun grow() = super.grow()\n"],
            &[
                "  fun java(j: Java) { j.side.grow(); j.side = null; j.setSide(null); j.open { it.size }; Java.make().side }\n",
            ],
            &["  fun plat() { platform().size; Platform().name.size }\n"],
            &["}\n"],
        ],
    ),
    (
        "src/commonMain/kotlin/lib/Shape.kt",
        &[
            &["package lib\n", "package other\n"],
            &[
                "interface Shape {\n",
                "internal interface Shape {\n",
                "abstract class Shape {\n",
            ],
            &[
                "  fun grow(): Shape\n",
                "  fun grow(): Circle = Circle(1)\n",
            ],
            &["  val size: Shape\n", "  val size get() = grow()\n"],
            &["}\n"],
            &[
                "fun Shape.grow(by: Int = 1) = this\n",
                "fun Circle.grow(): Circle = this\n",
                "fun <T> T.grow(): T = this\n",
            ],
            &["typealias Alias = Shape\n", "typealias Alias = Circle\n"],
        ],
    ),
    (
        "src/commonMain/kotlin/lib/Circle.kt",
        &[
            &["package lib\n"],
            &[
                "open class Circle(open val side: Shape) : Shape {\n",
                "open class Circle(val a: Int) {\n",
                "open class Circle private constructor(a: Int) : Java() {\n",
            ],
            &[
                "  constructor(a: Int) : this(Circle(a))\n",
                "  constructor(a: String) : this(1)\n",
            ],
            &[
                "  override fun grow() = this\n",
                "  override fun grow(): Shape = this\n",
            ],
            &[
                "  override val size = side.grow()\n",
                "  private val size = grow()\n",
            ],
            &[
                "  companion object { fun make(a: Int) = Circle(a) }\n",
                "  companion object { val make = Circle(1) }\n",
            ],
            &["}\n"],
            &["object Tools {\n"],
            &["  fun make(a: Int) = Circle(a)\n"],
            &[
                "  fun make(a: String): Shape = Circle(1)\n",
                "  fun make(a: Any): Shape = Circle(1)\n",
            ],
            &[
                "  fun each(use: Shape.() -> Unit) {}\n",
                "  fun each(use: (Circle) -> Unit) {}\n",
            ],
            &["}\n"],
            &[
                "enum class Kind { SMALL, BIG; fun next() = BIG }\n",
                "enum class Kind { SMALL, BIG; fun next(): Shape = Circle(1) }\n",
            ],
            &[
                "data class Point(val x: Shape, val y: Circle)\n",
                "class Point(val x: Shape) { operator fun component1() = x\n operator fun component2(): Circle = Circle(1) }\n",
            ],
            &[
                "operator fun Point.plus(other: Point) = x\n",
                "operator fun Point.get(at: Int) = y\n",
            ],
        ],
    ),
    (
        "src/commonMain/kotlin/lib/Again.kt",
        &[
            &["package lib\n", "package app\n", "package other\n"],
            &[
                "class Other\n",
                "class Circle(val side: Int)\n",
                "object Tools { fun make(a: Int) = 1 }\n",
                "typealias Shape = Circle\n",
            ],
            &[
                "fun Shape.grow(by: Int) = by\n",
                "fun make(a: Int) = a\n",
                "private fun Shape.grow(by: Int) = by\n",
            ],
            &[
                "class Broken : Shape { fun use() = grow().size }\n",
                "class Broken : Shape { fun use( = grow().size }\n",
                "class Broken : Shape { fun use() = \"\"\"${ grow().size }\n",
            ],
        ],
    ),
    (
        "build.gradle.kts",
        &[
            &["import lib.*\n", ""],
            &["fun make(a: Int) = a\n", "fun Shape.grow() = 1\n"],
            &["make(1).size\nTools.make(1).grow()\n"],
        ],
    ),
    (
        "src/commonMain/kotlin/lib/Platform.kt",
        &[
            &["package lib\n"],
            &[
                "expect fun platform(): Shape\n",
                "expect fun platform(): Circle\n",
            ],
            &["expect class Platform() { val name: Shape }\n"],
        ],
    ),
    (
        "src/jvmMain/kotlin/lib/Platform.jvm.kt",
        &[
            &["package lib\n"],
            &["actual fun platform(): Shape = Circle(1)\n"],
            &[
                "actual class Platform { actual val name: Shape = Circle(1) }\n",
                "actual typealias Platform = Java\n",
            ],
        ],
    ),
    (
        "src/nativeMain/kotlin/lib/Platform.native.kt",
        &[
            &["package lib\n"],
            &["actual fun platform(): Shape = Circle(1)\n"],
            &["actual class Platform { actual val name: Shape = Circle(1) }\n"],
        ],
    ),
    (
        "src/jvmMain/java/lib/Java.java",
        &[
            &["package lib;\n"],
            &[
                "public class Java {\n",
                "public class Java implements Shape {\n",
            ],
            &[
                "  public Shape getSide() { return null; }\n",
                "  public Circle getSide() { return null; }\n",
                "  public Shape side;\n",
            ],
            &["  public void setSide(Shape side) {}\n"],
            &[
                "  public void open(Use<Shape> use) {}\n",
                "  public void open(Use<Circle> use) {}\n",
            ],
            &[
                "  public static Java make() { return null; }\n",
                "  public static Circle make() { return null; }\n",
            ],
            &[
                "  Shape call() { CircleKt.plus(null, null); Circle.Companion.make(1).getSide(); return Tools.INSTANCE.make(1).getSize(); }\n",
            ],
            &["}\n"],
            &[
                "interface Use<T> { void use(T item); }\n",
                "interface Use<T> { int use(T item); }\n",
            ],
        ],
    ),
];

#[test]
fn an_edit_of_java_leads_to_the_same_as_a_fresh_run() {
    check::edits(&Jvm, JAVA, 8);
}

#[test]
fn an_edit_of_kotlin_leads_to_the_same_as_a_fresh_run() {
    check::edits(&Jvm, KOTLIN, 8);
}

/// The first variant of everything.
fn project(files: &[(&str, &[&[&str]])]) -> Texts {
    let files = files.iter().map(|(path, parts)| {
        let text = parts.iter().map(|variants| variants[0]).collect();
        ((*path).to_owned(), text)
    });
    files.collect()
}

#[test]
fn code_that_only_moves_changes_nothing_elsewhere() {
    check::moves(&Jvm, &project(JAVA));
    check::moves(&Jvm, &project(KOTLIN));
}

#[test]
fn an_unreadable_file_could_contain_anything() {
    check::unreadable_files(&Jvm, &project(JAVA), &[]);
    check::unreadable_files(&Jvm, &project(KOTLIN), &[]);
}

#[test]
fn broken_code_is_survived() {
    check::broken_code(&Jvm, &project(JAVA), 20);
    check::broken_code(&Jvm, &project(KOTLIN), 20);
}

#[test]
fn broken_states_are_survived() {
    check::broken_states(&Jvm, &project(JAVA), 20);
    check::broken_states(&Jvm, &project(KOTLIN), 20);
}

/// What the nested code uses. `@` marks what it can be linked to, and `@@` what only a wrong link
/// leads to: something in `Around` is found instead of a member of `Circle` when it is not known
/// what is in front of a name.
const JAVA_AROUND: &str = "\
class Circle { Circle size@; Circle grow@() { return this; } }
class Box<T> { T item@; }
interface Run { void run@(); }
interface Make { Circle make@(Circle seed@); }
class Around {
  int size@@; void grow@@() {} int item@@;
  static Circle start@(Circle a) { return a; }
  static Circle start@@(int a) { return null; }
  static void go@@(Run a) {}
  static Circle go@(Make a) { return null; }
}
class Main extends Around { Circle seed@;
";

const KOTLIN_AROUND: &str = "
class Circle { val size@ = this; fun grow@(): Circle = this
  operator fun plus(other: Circle): Circle = this
  operator fun get(at: Circle): Circle = this }
class Box<T>(val item@: T)
val size@@ = 1
fun grow@@() = 1
val item@@ = 1
fun start@(a: Circle? = null): Circle = Circle()
fun start@@(a: Int) = 1
fun go@(a: Circle.() -> Circle): Circle = Circle()
fun each@(a: (Circle) -> Circle): Circle = Circle()
class Main(val seed@: Circle) {
";

/// Every line is code around `<<before|middle|after>>`, in which `before` and `after` are repeated.
const JAVA_NESTED: &[&str] = &[
    "void run() { <<(|seed|).size>>; }",
    "void run() { <<(|seed.size|).grow()>>.size.grow(); }",
    "void run() { <<start(|seed|).size>>.size.grow(); }",
    "void run() { <<start(|seed|)>>.size.grow(); }",
    "void run() { <<|seed|.grow()>>.size.grow(); }",
    "void run() { <<|seed|.size>>.grow(); }",
    "void run() { seed = <<true ? seed.size : (|seed|).grow()>>; }",
    "void run() { var a@ = <<(|seed|).size>>; a.size.grow(); }",
    "void run() { <<{ var size@ = seed; |size.size.grow();|}>> }",
    "void run() { <<{ var item@@ = seed; |seed.grow();|}>> } void after() { seed.size.grow(); }",
    "void run() { <<go(() -> { |seed.size.grow();| });>> }",
    "void run() { <<go(it -> |it.size|.grow()).size>>.grow(); }",
    "void run() { <<go(item@ -> |item.size|.grow()).size>>.grow(); }",
    "void run() { <<if (seed.size == null) seed.grow(); else |seed.size.grow();|>> seed.size.grow(); }",
    "void run() { <<if (seed instanceof Circle item@ && item.size == null) { |item.grow();| }>> }",
    "void run() { <<while (true) { Circle size@ = seed.size; |size.size.grow();| }>> }",
    "void run() { <<new Around() { void in() { |seed.size.grow();| } };>> }",
    "void run() { <<switch (1) { case 1: Circle size@ = seed; |size.size.grow();| }>> }",
    "void run() { <<seed.size = (|seed.size|)>>; seed.size.grow(); }",
    "String b@ = <<\"\" + (|seed.size|)>>; void run() { seed.size.grow(); }",
    "String b@ = <<|\"\"| + seed.size>>; void run() { seed.size.grow(); }",
    "<<class In { Circle size@; void in() { size.grow(); } |Circle item@;| }>>",
    "Circle a@ = <<start(|seed|).size>>; void run() { a.size.grow(); }",
    "<<Box<|Circle|> >> a@; void run() { a<<||.item>>.size.grow(); }",
];

const KOTLIN_NESTED: &[&str] = &[
    "fun run() { <<(|seed|).size>> }",
    "fun run() { <<(|seed.size|).grow()>>.size.grow() }",
    "fun run() { <<start(|seed|).size>>.size.grow() }",
    "fun run() { <<start(|seed|)>>.size.grow() }",
    "fun run() { <<|seed|.grow()>>.size.grow() }",
    "fun run() { <<|seed|.size>>.grow() }",
    "fun run() { <<|seed|!!.size>>.grow() }",
    "fun run() { <<|seed|?.size>>?.grow() }",
    "fun run() { <<|seed|[seed].size>>.grow() }",
    "fun run() { <<seed[|seed|].size>>.grow() }",
    "fun run() { <<seed + (|seed|).size>>.grow() }",
    "fun run() { <<(|seed| + seed.size)>>.grow().size }",
    "fun run() { (<<|seed| + seed.size>>).grow().size }",
    "fun run() { (<<seed ?: |seed|>>).size.grow() }",
    "fun run() { <<(seed ?: |seed|).size>>.grow() }",
    "fun run() { <<go { size; |grow()| }.size>>.grow().size }",
    "fun run() { <<each { it.size.grow(); |it.size| }.size>>.grow().size }",
    "fun run() { <<each { item@ -> item.size.grow(); |item.size| }.size>>.grow() }",
    "fun run() { <<if (seed.size == seed) seed.grow() else |seed.size.grow()|>>; seed.size }",
    "fun run() { <<(if (seed.size == seed) seed else |seed.size|).grow()>>.size }",
    "fun run() { <<when (val item@ = seed) { seed -> item.size; else -> |item.size.grow()| }.grow()>>.size }",
    "fun run() { <<while (true) { val size@ = seed.size; |size.size.grow()| }>> }",
    "fun run() { <<while (true) { val item@@ = seed.size; |seed.size.grow()| }>>; seed.size }",
    "fun run() { <<object : Any() { val size@ = seed; fun in1() { |size.size.grow()| } }>> }",
    "fun run() { <<\"${ seed.size; |seed.size.grow()| }\">> }",
    "fun run() { <<try { seed.size; |seed.size.grow()| } finally { seed.size }>> }",
    "fun run() { <<fun item(size@: Circle) { size.size; |seed.size.grow()|; size.grow() }>> }",
    "<<inner class In { val size@ = seed; fun a() = size.grow(); |val b@ = size| }>>",
    "val a@ = <<start(|seed|).size>>; fun run() { a.size.grow() }",
    "val a@ = <<go { size.size; |size| }.size>>; fun run() { a.size.grow() }",
    "val a@: <<Box<|Circle|> >> = null!!; fun run() { a<<||.item>>.size.grow() }",
    "val a@: <<(Circle) -> |Circle|>> = null!!; fun run() { a; seed.size }",
];

/// Writes out what a line repeats.
fn repeated(line: &str, depth: usize) -> String {
    let mut text = String::new();
    let mut rest = line;
    while let Some((before, nested)) = rest.split_once("<<") {
        let (nested, after) = nested.split_once(">>").expect("an end");
        let mut parts = nested.split('|');
        let mut part = || parts.next().expect("three parts");
        text += before;
        text += &part().repeat(depth);
        text += part();
        text += &part().repeat(depth);
        rest = after;
    }
    text + rest
}

/// Checks all lines at once, because every run reads the library.
fn nested(end: &str, around: &str, lines: &[&str]) {
    check::nesting(&Jvm, |depth| {
        let files = lines.iter().enumerate().map(|(number, line)| {
            let line = repeated(line, depth);
            let text = format!("package c{number};\n{around}{line}\n}}\n");
            // What a name leads to is told apart by the rest of the line.
            let text = text.replace("@@", &format!("/*{number} wrong*/\n"));
            let text = text.replace('@', &format!("/*{number}*/\n"));
            (format!("c{number}{end}"), text)
        });
        files.collect()
    });
}

#[test]
fn java_that_is_nested_too_deep_stays_open() {
    nested("/Main.java", JAVA_AROUND, JAVA_NESTED);
}

#[test]
fn kotlin_that_is_nested_too_deep_stays_open() {
    nested("/Main.kt", KOTLIN_AROUND, KOTLIN_NESTED);
}
