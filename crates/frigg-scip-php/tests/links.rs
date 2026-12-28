//! What names lead to.

use std::collections::BTreeMap;

use frigg_scip::check::{self, Texts};
use frigg_scip_php::Php;

/// Resolves a project and compares every line that ends with `//=` with what is behind that: the
/// symbols of all names on the line, but not those of variables and of what the line declares.
/// `name?` is an open name, and `|` stands between several symbols of one name.
#[track_caller]
fn expect(files: &[(&str, &str)]) {
    let texts = files
        .iter()
        .map(|(path, text)| ((*path).to_owned(), format!("<?php\n{text}")));
    let texts = texts.collect::<Texts>();
    let run = check::run(&Php, &texts, None);
    let mut count = 0;
    let mut wrong = String::new();
    for (path, text) in &texts {
        let Some(document) = run.documents.get(path) else {
            continue;
        };
        let mut lines = BTreeMap::<_, BTreeMap<_, Vec<_>>>::new();
        for occurrence in document.occurrences.iter().filter(|one| !one.is_definition) {
            let symbol = &document.symbols[occurrence.symbol as usize];
            let name = match symbol.strip_prefix("frigg php . . ") {
                Some(name) => name.to_owned(),
                None => match symbol.strip_prefix("frigg open php . ") {
                    Some(name) => name.trim_end_matches('.').to_owned() + "?",
                    None => continue,
                },
            };
            let line = lines
                .entry(occurrence.place.start_line as usize)
                .or_default();
            line.entry(occurrence.place).or_default().push(name);
        }
        for (number, line) in text.lines().enumerate() {
            let Some((code, wanted)) = line.split_once("//=") else {
                continue;
            };
            count += 1;
            let names = lines
                .remove(&number)
                .unwrap_or_default()
                .into_values()
                .map(|mut names| {
                    names.sort();
                    names.join("|")
                });
            let found = names.collect::<Vec<_>>().join(" ");
            if found != wanted.trim() {
                wrong += &format!(
                    "{path}: {}\n   is {found}\n  not {}\n",
                    code.trim(),
                    wanted.trim()
                );
            }
        }
    }
    assert!(wrong.is_empty(), "\n{wrong}");
    assert!(count > 0, "nothing is expected");
}

#[test]
fn names_follow_namespaces_and_imports() {
    expect(&[
        (
            "a.php",
            "namespace App; class A { const C = 1; } interface I {} function f() {} const K = 1;",
        ),
        (
            "b.php",
            "class A {} function g() {} const L = 1; function f() {} const lower = 1;",
        ),
        (
            "c.php",
            r"namespace Lib;
use App\A as One, App\I;             //= App/A# App/A# App/I#
use App\{A as Three, function f};    //= App/A# App/A# App/f().
use const App\K;                     //= App/K.
use App\Missing;                     //=
class Two extends One implements I { //= App/A# App/I#
}
new Two; new \A; new namespace\Two; new A;   //= Lib/Two# A# Lib/Two#
new Missing; new \Exception; new Exception;  //=
new ONE; new three; F(); \G();               //= App/A# App/A# App/f(). g().
f(); g(); \f(); namespace\g(); \App\f();     //= App/f(). g(). f(). App/f().
echo K, L, \App\K, M, PHP_EOL, l, \Lower;    //= App/K. L. App/K.
echo One::C, one::C, One::c;                 //= App/A# App/A#C. App/A# App/A#C. App/A#
function h(One|\A|null $a, ?I $b): A&I {}    //= App/A# A# App/I# App/I#
/** @param One[]|\A<I> $a */ function i($a) {} //= App/A# A# App/I#
",
        ),
        (
            "d.php",
            r"namespace One { class A {} new A; }  //= One/A#
namespace Two { use One\A; new A; }          //= One/A# One/A#
namespace { new A; }                         //= A#
",
        ),
        (
            "e.php",
            "use App\\A as One; //= App/A# App/A#\nreturn [One::class]; //= App/A#",
        ),
        (
            "f.php",
            "use App\\A as One; //= App/A# App/A#\n/** @var One $a */ if ($a) { new One; } //= App/A# App/A#",
        ),
    ]);
}

const CLASSES: &str = r"
interface Runs { function run(): static; }
abstract class Base implements Runs {
    const LIMIT = 1;
    public ?Base $next = null;
    protected static self $one;
    private $own;
    public function run(): static { return $this; }
    public static function make(): static { return new static; }
    protected function inner() {}
}
trait Sees {
    public $seen;
    public function look(): self { return $this; }
    abstract function name(): Child;
}
class Child extends Base {
    use Sees;
    public function run(): static { return $this; }
    public function name(): Child { return $this; }
}
class Other extends Base { function other() {} }
";

#[test]
fn members_come_from_the_class_its_traits_and_its_parents() {
    expect(&[
        ("classes.php", CLASSES),
        (
            "use.php",
            r"function f(Child $child, Base $base, Runs $runs) {
    $child->run()->look()->name();   //= Child#run(). Sees#look(). Child#name().
    $child->inner(); $child->next->run(); //= Base#inner(). Base#$next. Base#run().
    $base->RUN(); $base->look();     //= Base#run(). look?
    $runs->run()->run();             //= Runs#run(). Runs#run().
    Child::make()->seen;             //= Child# Base#make(). Sees#$seen.
    Child::LIMIT; $child::LIMIT;     //= Child# Base#LIMIT. Base#LIMIT.
    $child->missing; $child->LIMIT;  //=
    $child?->next?->next;            //= Base#$next. Base#$next.
    [$child, 'run']; [Child::class, 'make']; //= Child#run(). Child# Base#make().
}
class Last extends Child {           //= Child#
    function run(): static {
        parent::run()->look();       //= Child#run(). Sees#look().
        self::$one->run(); static::make()->name(); //= Base#$one. Base#run(). Base#make(). Child#name().
        return $this->run();         //= Last#run().
    }
}
",
        ),
    ]);
}

/// A class that is not in the repository can have any member.
#[test]
fn names_are_open_when_the_repository_does_not_settle_them() {
    expect(&[
        (
            "classes.php",
            "class A extends \\Vendor\\Base { function own() {} }\nclass B { function __call($name, $values) {} private function hidden() {} function other() {} }",
        ),
        (
            "use.php",
            r"function f(A $a, B $b, \Vendor\C $c, $d) {
    $a->own(); $a->other();          //= A#own(). other?
    $b->other(); $b->own(); $b->hidden(); $b->nobody(); //= B#other(). own? hidden?
    $c->own(); $d->own(); $d->nobody(); //= own? own?
    $a->$d(); $d(); new $d;          //=
}
",
        ),
        (
            "alias.php",
            "class_alias('B', 'Old'); function g() { class_alias('B', 'Fake'); } new Old; new Fake; //= B#",
        ),
        ("one/A.php", "namespace Two; class A {}"),
        ("two/A.php", "namespace Two; class A {}"),
        ("two/use.php", "new \\Two\\A; //= a?"),
    ]);
}

#[test]
fn conditions_and_assignments_say_what_a_variable_is() {
    expect(&[
        ("classes.php", CLASSES),
        (
            "use.php",
            r"function f(Base $base, $any) {
    if ($base instanceof Child) { $base->run(); } else { $base->run(); } //= Child# Child#run(). Base#run().
    if (!$any instanceof Child) { return; }  //= Child#
    $any->run();                             //= Child#run().
    $any = new Other;                        //= Other#
    $any->other();                           //= Other#other().
    while ($any) { $any->run(); $any = $any->next; } //= Base#run(). Base#$next.
    $one = $base->next ?? new Other;         //= Base#$next. Other#
    $two = $any ? new Child : new Other;     //= Child# Other#
    $two->run();                             //= Base#run().|Child#run().
    if ($base->next instanceof Child) {      //= Base#$next. Child#
        $base->next->run();                  //= Base#$next. Child#run().
        $base->next = new Other;             //= Base#$next. Other#
        $base->next->other();                //= Base#$next. Other#other().
    }
    try { $base = new Child; } catch (Exception $e) { $base->run(); } //= Child# Base#run().
    [$one, 'two' => $two] = [new Child, 'two' => new Other]; //= Child# Other#
    $one->run(); $two->other();              //= Child#run(). Other#other().
    foreach ([new Child] as $one) { $one->run(); } //= Child# Child#run().
    $same = &$one; $same = $any; $one->run(); //= Base#run().
    match (true) { $any instanceof Child => $any->run(), default => 1 }; //= Child# Child#run().
}
function g(Child $a, Child $b, Child $c, Child $d, Child $e, Base $f) {
    while (true) { $a->run(); $a = $b; $b = $c; $c = $d; $d = $e; $e = $f; } //= run?
}
function h(Child $a, Child $b) {
    while (1) { while (2) { while (3) { while (4) { $b->run(); $a->run(); $b = new Other; } } } } //= run? Child#run(). Other#
    return $b->run(); while (1) { $a->run(); } //= run? Child#run().
}
",
        ),
    ]);
}

const GENERIC: &str = r"
/** @template TKey @template T
 * @template TValue
 * @implements IteratorAggregate<TKey, TValue> */
class Items implements IteratorAggregate {
    /** @param array<TKey, TValue> $items */
    function __construct(array $items = []) {}
    /** @return TValue */ function first() {}
    /** @template U
     * @param callable(TValue): U $to
     * @return static<TKey, U> */ function map(callable $to) {}
    /** @param callable($this, TValue): void $then
     * @return $this */ function each($then) {}
    /** @return array<TKey, TValue> */ function all(): array {}
    /** @return self<TKey, TValue> */ function copy() {}
}
/** @extends Items<int, Child> */
class Children extends Items { }
/** @template T of Base
 * @param class-string<T> $name
 * @return T */
function make(string $name) {}
/** @return ($all is true ? Child[] : Other) */
function get(bool $all = false) {}
";

#[test]
fn comments_have_types_that_php_does_not_know() {
    let generic = GENERIC.replace("@template TKey @template T\n", "@template TKey\n");
    expect(&[
        ("classes.php", CLASSES),
        ("generic.php", &generic),
        (
            "use.php",
            r"$items = new Items([new Child]);         //= Items#|Items#__construct(). Child#
$items->first()->run(); $items->copy()->first()->run(); //= Items#first(). Child#run(). Items#copy(). Items#first(). Child#run().
$items->map(fn($one) => $one->run()->next)->first()->run(); //= Items#map(). Child#run(). Base#$next. Items#first(). Base#run().
$items->each(function ($items, $one) { $items->first(); $one->run(); })->first(); //= Items#each(). Items#first(). Child#run(). Items#first().
foreach ($items as $one) { $one->run(); }    //= Child#run().
foreach ((new Children)->all() as $one) { $one->look(); } //= Children#|Items#__construct(). Items#all(). Sees#look().
(new Children)->map(fn($one) => new Other)->first()->run(); //= Children#|Items#__construct(). Items#map(). Other# first? run?
make(Other::class)->other(); make($x)->run(); //= make(). Other# Other#other(). make(). run?
get()->other(); get(true)[0]->look();        //= get(). Other#other(). get(). look?
/** @var Other $x */
$x->other();                                 //= Other#other().
",
        ),
    ]);
}

#[test]
fn functions_of_php_hand_on_what_they_get() {
    expect(&[
        ("classes.php", CLASSES),
        (
            "use.php",
            r"/** @var array<string, Child> $all */
array_map(fn($one) => $one->run(), $all)['a']->look(); //= Child#run(). Sees#look().
array_values(array_filter($all, fn($one) => $one->look()))[0]->look(); //= Sees#look(). Sees#look().
usort($all, fn($a, $b) => $a->run() <=> $b->run()); //= Child#run(). Child#run().
array_pop($all)->look(); end($all)->look();  //= Sees#look(). Sees#look().
(new ReflectionClass($all))->getAttributes(Child::class)[0]->newInstance()->look(); //= Child# Sees#look().
(new ArrayIterator($all))->current()->look(); //= Sees#look().
$f = function () { return $this->own; };     //= own?
Closure::bind(function () { return $this->look(); }, new Child, Child::class); //= Sees#look(). Child# Child#
",
        ),
    ]);
}

#[test]
fn traits_get_what_all_classes_that_use_them_have() {
    expect(&[
        (
            "traits.php",
            r"trait One {
    use Two;                                 //= Two#
    function f() { $this->shared(); $this->own(); $this->name(); $this->all; } //= Base#shared(). own? Two#name(). Base#$all.
}
trait Two { abstract function name(); function g() { $this->shared(); self::shared(); } } //= Base#shared(). Base#shared().
trait Three { function f() { $this->shared(); } } //= shared?
",
        ),
        (
            "classes.php",
            r"class Base { protected $all; protected function shared() {} }
class A extends Base { use One; private function own() {} } //= Base# One#
class B extends Base { use One, Two { g as h; Two::g insteadof One; } private function own() {} } //= Base# One# Two# Two#g(). Two# Two#g(). One#
(new B)->h();                                //= B# Two#g().
",
        ),
    ]);
}

/// A comment can say more about what a class has from its parent.
#[test]
fn comments_describe_what_a_parent_has() {
    expect(&[
        (
            "classes.php",
            r"class Item { function own() {} }
class Show { protected $item; function get() { return $this->item; } }
/** @property Item $item
 * @method self::ONE|Item get() */
class ShowItem extends Show { function f() { $this->item->own(); $this->get(); } } //= Show# ShowItem#$item. Item#own(). Show#get().
class Last extends ShowItem { function f() { $this->item->own(); } } //= ShowItem# ShowItem#$item. Item#own().
class Real extends ShowItem { public $item; function f() { $this->item; } } //= ShowItem# Real#$item.
",
        ),
        (
            "use.php",
            "(new Show)->get(); (new ShowItem)->get(); //= Show# Show#get(). ShowItem# Show#get().",
        ),
    ]);
}

/// What one trait asks for comes from another one, whichever the class names first.
#[test]
fn traits_get_abstract_methods_from_each_other() {
    expect(&[(
        "a.php",
        r"trait Asks { abstract function run(); function f() { $this->run(); } } //= Asks#run().
trait Has { function run() {} }
trait Around { use Has; }
class One { use Asks, Has; function g() { $this->run(); } }      //= Asks# Has# Has#run().
class Two { use Has, Asks; function g() { $this->run(); } }      //= Has# Asks# Has#run().
class Three { use Asks, Around; function g() { $this->run(); } } //= Asks# Around# Has#run().
abstract class Four { use Asks; function g() { $this->run(); } } //= Asks# Asks#run().
",
    )]);
}

/// PHP does not say which of several declarations counts, so none of them is certain.
#[test]
fn names_are_open_when_several_declarations_fit() {
    expect(&[
        ("classes.php", CLASSES),
        (
            "interfaces.php",
            r"interface One { function run(); function both(); }
interface Two { function both(); }
interface Three extends One { function run(); } //= One#
abstract class A implements One, Two {}      //= One# Two#
abstract class B implements One, Three {}    //= One# Three#
abstract class C extends A implements Two { function both() {} } //= A# Two#
function f(A $a, B $b, C $c) {               //= A# B# C#
    $a->both(); $a->run();                   //= both? One#run().
    $b->both(); $b->run(); $c->both();       //= One#both(). Three#run(). C#both().
}
",
        ),
        (
            "traits.php",
            r"trait T { public $all; function run() {} function own() {} }
trait U { public $all; function run() {} }
trait V { use U; }                           //= U#
class Both { use T, V; }                     //= T# V#
class Chosen { use T, U { T::run insteadof U; U::run as other; } } //= T# U# T# T#run(). U# U# U#run().
(new Both)->run(); (new Both)->own(); (new Both)->all; //= Both# run? Both# T#own(). Both# all?
(new Chosen)->run(); (new Chosen)->other();  //= Chosen# T#run(). Chosen# U#run().
",
        ),
        (
            "comments.php",
            r"class M { function run() {} function own() {} }
class N { function run() {} }
/** @mixin M
 * @mixin N */ class Blend { function __call($name, $values) {} }
(new Blend)->run(); (new Blend)->own();      //= Blend# run? Blend# M#own().
/** @property Child $it */ trait P {}        //= Child#
/** @property Other $it */ trait Q {}        //= Other#
class R { use P, Q; function __get($name) {} } //= P# Q#
(new R)->it->look();                         //= R# it? look?
interface I { /** @param Child $x */ function to($x); } //= Child#
interface J { /** @param Other $x */ function to($x); } //= Other#
class K implements I, J { function to($x) { $x->run(); } } //= I# J# run?
/** @param Child $x
 * @param Other $x */ function either($x) { $x->run(); } //= Other# Base#run().|Child#run().
",
        ),
        (
            "repeated.php",
            r"if (X) { class Twice { function a() {} function b() {} } } else { class Twice { function a() {} } }
if (X) { function twice() {} const NO = 1; } else { function twice() {} }
if (X) { define('TWICE', 1); } else { define('TWICE', new Child); } //= Child#
(new Twice)->a(); (new Twice)->b(); twice(); //= twice? a? twice? Twice#b(). twice?
TWICE; TWICE->look();                        //= twice? twice? look?
class Below extends Twice {}                 //= twice?
class Same { function a() {} function a() {} }
(new Same)->a();                             //= Same# a?
class_alias('Same', 'Alias'); if (X) { class Alias {} }
new Alias;                                   //= alias?
class_alias('Same', 'Old'); if (false) { class Old extends Same {} function stub() {} } //= Same#
new Old; stub();                             //= Same# stub?
",
        ),
        (
            "imports.php",
            r"namespace App;
use One; use \Two as One;                    //= One# Two# Two#
new One;                                     //= one?
",
        ),
        (
            "calls.php",
            r"class L { /** @param callable(Child): void $f */ function each($f, &$x) {} } //= Child#
class R2 { /** @param callable(Other): void $f */ function each($f, &$x) {} } //= Other#
function g(L|R2 $any, Child $x) {            //= L# R2# Child#
    $any->each(function ($one) { $one->run(); }, $x); //= L#each().|R2#each(). Base#run().|Child#run().
    $x->run();                               //= run?
}
",
        ),
    ]);
}

/// Code that must not use a member gets `__call` instead.
#[test]
fn visibility_decides_whether_a_class_answers_itself() {
    expect(&[
        (
            "router.php",
            r"/** @mixin Registrar */ class Router { //= Registrar#
    protected function prefix() { $this->prefix(); } //= Router#prefix().
    function __call($a, $b) {}
}
class Registrar { function prefix() {} }
class Mine extends Router { function f(Router $other) { $other->prefix(); } } //= Router# Router# Router#prefix().
class Plain { protected function prefix() {} }
class Test extends \Vendor\Test { function f(Router $router) { $router->prefix(); } } //= Router# prefix?
",
        ),
        (
            "use.php",
            "(new Router)->prefix(); (new Plain)->prefix(); //= Router# Registrar#prefix(). Plain# Plain#prefix().",
        ),
    ]);
}

#[test]
fn declarations_say_what_they_implement() {
    let texts = [("a.php", format!("<?php{CLASSES}"))];
    let texts = texts
        .into_iter()
        .map(|(path, text)| (path.to_owned(), text));
    let run = check::run(&Php, &texts.collect(), None);
    let text = run.documents["a.php"].to_string();
    let lines = text
        .lines()
        .filter_map(|line| line.split_once(" = "))
        .map(|(_, line)| line);
    let lines = lines.filter(|line| line.contains(" implements ") || line.contains(" of "));
    let found = lines
        .map(|line| line.replace("frigg php . . ", ""))
        .collect::<Vec<_>>();
    let wanted = [
        "Base# Class implements Runs#",
        "Base#$next. Property of Base#",
        "Base#$one. Property of Base#",
        "Base#run(). Method implements Runs#run().",
        "Sees#look(). Method of Sees#",
        "Sees#name(). Method of Child#",
        "Child# Class implements Base# implements Runs#",
        "Child#run(). Method implements Base#run(). implements Runs#run().",
        "Child#name(). Method implements Sees#name(). of Child#",
        "Other# Class implements Base# implements Runs#",
    ];
    assert_eq!(found, wanted);
}
