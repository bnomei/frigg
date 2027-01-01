//! PHP reference targets, open names, visibility and implementation links.

mod support;

use frigg_scip::{File, OPEN_PREFIX, check, update};
use frigg_scip_php::Php;
use support::expect;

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
            "use App\\A as One; //= App/A# App/A#\n/** @var One $a */ if ($a) { new One; } //= App/A# a? App/A#",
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

/// A subclass can replace an inferred value without a native type constraint.
#[test]
fn values_of_a_class_can_differ_in_the_classes_below() {
    expect(&[
        (
            "classes.php",
            r"class One { function run() {} }
class Two { function run() {} }
abstract class Page {
    const MODEL = One::class;                //= One#
    const FIXED = One::class;                //= One#
    protected $model = One::class;           //= One#
    static function make() { return new One; } //= One#
    static function made(): One { return new One; } //= One# One#
    function f(Page $other) {                //= Page#
        (new (static::MODEL))->run();        //= Page#MODEL. run?
        (new (self::MODEL))->run();          //= Page#MODEL. One#run().
        (new (static::FIXED))->run();        //= Page#FIXED. One#run().
        (new $this->model)->run();           //= Page#$model. run?
        $other->make()->run();               //= Page#make(). run?
        Page::make()->run();                 //= Page# Page#make(). One#run().
        $other->made()->run();               //= Page#made(). One#run().
    }
}
",
        ),
        (
            "below.php",
            r"class Middle extends Page {}         //= Page#
class Last extends Middle {                  //= Middle#
    use Other;                               //= Other#
    const MODEL = Two::class;                //= Two#
    protected $model = Two::class;           //= Two#
    static function made(): Two { return new Two; } //= Two# Two#
}
trait Other { static function make() { return new Two; } } //= Two#
function g(Last $last) { $last->make()->run(); (new ($last::MODEL))->run(); } //= Last# Other#make(). Two#run(). Last#MODEL. Two#run().
",
        ),
    ]);
}

/// Missing parents can supply project members; an entirely external class is different.
#[test]
fn names_are_open_when_the_repository_does_not_settle_them() {
    expect(&[
        (
            "classes.php",
            "class A extends \\Vendor\\Base { public $own; function own() {} }\nclass B { function __call($name, $values) {} private function hidden() {} function other() {} }",
        ),
        (
            "use.php",
            r"function f(A $a, B $b, \Vendor\C $c, $d) {
    $a->own(); $a->other();          //= A#own(). other?
    $b->other(); $b->own(); $b->hidden(); $b->nobody(); //= B#other(). own? hidden?
    $c->own(); $d->own(); $d->nobody(); //= own?
    \Vendor\C::own(); \Vendor\C::$own; //=
    $e = new \stdClass; $e->own; $d->own; $e->own(); //= own? own?
    $a->$d(); $d(); new $d;          //=
}
",
        ),
        (
            "alias.php",
            r#"class_alias('B', 'Old'); class_alias("App\\B", "Lib\\Old"); new Old; new \Lib\Old; //= B# old?
function g() { class_alias('B', 'Maybe'); } new Maybe; //= maybe?
foreach (['Later' => 1, 'no name' => 2] as $name => $_) { class_alias('B', $name); } new Later; //= later?"#,
        ),
        ("one/A.php", "namespace Two; class A {}"),
        ("two/A.php", "namespace Two; class A {}"),
        ("two/use.php", "new \\Two\\A; //= a?"),
    ]);
}

#[test]
fn names_are_open_when_a_file_cannot_be_read() {
    let code = "<?php class Known {} new Known; new Other; f(); echo C; $a->run(); Other::make();";
    let files = ["a.php", "Other.php"].map(|path| File {
        path: path.to_owned(),
        bytes: code.len() as u64,
        signature: 1,
    });
    let mut symbols = Vec::new();
    let updated = update(
        &Php,
        1,
        &files,
        |path| (path == "a.php").then(|| code.to_owned()),
        None,
        |document| document,
        |_, document| {
            symbols.extend(document.into_iter().flat_map(|document| document.symbols));
            Ok(())
        },
    );
    updated.expect("nothing here can fail");
    let open = symbols
        .iter()
        .filter_map(|symbol| symbol.strip_prefix(OPEN_PREFIX))
        .collect::<Vec<_>>();
    let wanted = [
        "php . other.",
        "php . f.",
        "php . c.",
        "php . run.",
        "php . make.",
        "php . a.",
    ];
    assert_eq!(open, wanted);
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
interface Known extends Vendor\Container { function get(); } interface Gets { function get(); } interface Has { function get(); }
function i(Vendor\Container $a, Gets $b) {
    if ($a instanceof Known) { $a->get(); }  //= Known# Known#get().
    $a->get();                               //=
    $a instanceof Gets && $a->get(); $a->get(); //= Gets# Gets#get().
    if ($b instanceof Has) { $b->get(); }    //= Has# Gets#get().|Has#get().
    $b->get();                               //= Gets#get().
    if ($b instanceof Child) { $b->run(); }  //= Child# Child#run().
    $b->run();                               //= Child#run().
    $any = $b ? $a : new Child; $any->get(); $any->run(); //= Child# Child#run().
}
",
        ),
    ]);
}

#[test]
fn references_can_change_a_variable() {
    expect(&[
        ("classes.php", CLASSES),
        (
            "local.php",
            r"function a(Child $one) {                     //= Child#
    $list = [$one, 'k' => $one];
    foreach ($list as &$item) { $item->run(); $item = new Other; } //= Child#run(). Other#
    $list[0]->run();                         //= run?
    $list = ['k' => $one]; $part = &$list['k']; $list['k']->run(); //= Child#run().
    $part = new Other; $list['k']->run();    //= Other# run?
    $pair = [$one, $one]; [, &$second] = $pair; $second = new Other; $pair[1]->run(); //= Other# run?
    $kept = [&$one]; $one = new Child; $one->run(); //= Child# run?
}
function b(array $all) {
    $two = new Child; $same = &$two;         //= Child#
    while ($all) { $same->run(); $two = new Other; } //= Base#run().|Child#run(). Other#
    $f = function () use (&$three) { $three = new Other; }; //= Other#
    $three = new Child; $three->run();       //= Child# Child#run().
    $f(); $three->run();                     //= Base#run().|Child#run().
    $list = [new Child]; array_push($list, new Other); array_shift($list)->run(); //= Child# Other# Base#run().|Child#run().
    array_walk($list, function (&$one) { $one = 1; }); $list[0]->run(); //= run?
}
class Has {
    public $own;
    function f(Has $other) {                 //= Has#
        $this->own = new Child; $this->own->run(); //= Has#$own. Child# Has#$own. Child#run().
        $other->own = new Other; $this->own->run(); //= Has#$own. Other# Has#$own. run?
        $this->own = new Child; $r = &$this->own; $r = 1; $this->own->run(); //= Has#$own. Child# Has#$own. Has#$own. run?
    }
}
",
        ),
        (
            "elsewhere.php",
            r"function change() { global $one; $one = new Other; } //= Other#
function c($name) {
    global $one; $one = new Child; end($name); $one->run(); $one->look(); //= Child# Child#run(). look?
    $one = new Child; change(); $one->run(); //= Child# change(). run?
    static $two; $two = new Child; $two->run(); $two->look(); //= Child# Child#run(). look?
    /** @var Child $three */ global $three;  //= Child#
    change(); $three->look();                //= change(). Sees#look().
    $four = new Child; change(); $four->look(); //= Child# change(). Sees#look().
    include 'other.php'; $four->look();      //= look?
    $four = new Child; $$name = 1; $four->look(); //= Child# look?
    $GLOBALS['one'] = $four = $one = new Child; $four->look(); //= Child# Sees#look().
    $GLOBALS['one'] = 1; $one->look();       //= look?
    $four = new Child; try { extract($name); f(); } catch (Error $e) { $four->look(); } //= Child# look?
}
function d(Child &$one) { change(); $one->look(); $one = new Other; change(); $one->run(); } //= Child# change(). Sees#look(). Other# change(). Base#run().|Child#run().
",
        ),
    ]);
}

#[test]
fn keys_mean_what_they_mean_in_php() {
    expect(&[
        ("classes.php", CLASSES),
        (
            "use.php",
            r#"const K = 'real';
function f() {
    $all = ['K' => new Child, 'real' => new Other]; //= Child# Other#
    $all[K]->run(); $all['K']->run(); echo "$all[K]"; //= K. Base#run().|Child#run(). Child#run().
    echo "{$all[K]->run()} $all[K] {$all['K']->run()}"; //= K. Base#run().|Child#run(). Child#run().
    $all = ['k' => new Child, 'k' => new Other]; $all['k']->other(); //= Child# Other# Other#other().
    $all = [2 => new Child, new Other, 0 => new Child]; //= Child# Other# Child#
    $all[3]->other(); $all[0]->look(); $all[2]->look(); //= Other#other(). Sees#look(). Sees#look().
    $all = [new Child, '0' => new Other]; $all[0]->other(); //= Child# Other# Other#other().
    $all = [7 => new Child]; $all[07] = new Other; $all[7]->run(); //= Child# Other# Base#run().|Child#run().
}
"#,
        ),
    ]);
}

/// Preserve an open alternative alongside known targets.
#[test]
fn names_can_mean_more_than_what_is_known() {
    expect(&[
        ("classes.php", CLASSES),
        (
            "functions.php",
            r"namespace App;
if (X) { function twice() {} function both() {} const NO = 1; }
if (Y) { function twice() {} }
/** @return ($all is null ? \Child : \Other) */ function no($all = null) {} //= Child# Other#
/** @return ($all is null ? \Child : \Other) */ function other($all = 5) {} //= Child# Other#
",
        ),
        ("global.php", "function both() {} const NO = 2;"),
        (
            "use.php",
            r"namespace App;
both(); echo NO; twice();                    //= both? no? twice?
array_map('App\both', []); array_map('App\twice', []); //= App/both(). twice?
no()->look(); no(1)->run(); other()->other(); //= App/no(). Sees#look(). App/no(). Base#run().|Child#run(). App/other(). Other#other().
class Half extends \Vendor\Base {}
function g(\Child|\Vendor\Some $one) { $one->look(); } //= Child# Sees#look().
function f(\Child|Half $one, $any) {         //= Child# App/Half#
    $one->look();                            //= Sees#look().|look?
    declare(ticks=1) { $one = new \Child; if ($any) { $one = new \Other; } } //= Child# Other#
    $one->run();                             //= Base#run().|Child#run().
    assert($one instanceof \Child, new \Other); $one->look(); //= Child# Other# Sees#look().
}
class NoIterator { public $own; function current(): \Child {} } //= Child#
class IsIterator implements \Iterator { function current(): \Child {} } //= Child#
foreach (new NoIterator as $a) { $a->look(); } foreach (new IsIterator as $b) { $b->look(); } //= App/NoIterator# look? App/IsIterator# Sees#look().
class Gives { function __get($name) { return $this->$name(); } function fullName() {} }
(new Gives)->full_name; (new Gives)->look; $any->fullName; //= App/Gives# full_name? App/Gives# any? fullname?
",
        ),
    ]);
}

/// A string can identify a class; `null` cannot.
#[test]
fn texts_can_name_any_class() {
    expect(&[
        ("classes.php", CLASSES),
        (
            "use.php",
            r"function f(?string $name, ?Child $child, $any) { //= Child#
    $class = $name ?? Child::class; (new $class)->run(); //= Child# run?
    $class = $name ?: Child::class; (new $class)->run(); //= Child# run?
    $name ??= Child::class; $name::make();   //= Child# make?
    $class = null; $class ??= Child::class; (new $class)->run(); //= Child# Child#run().
    $class = $any ? Child::class : 'Some' . $any; (new $class)->run(); //= Child# run?
    ($child ?? new Other)->run(); ($child ?: new Child)->look(); //= Other# Base#run().|Child#run(). Child# Sees#look().
}
",
        ),
    ]);
}

#[test]
fn code_that_may_not_run_changes_nothing_for_certain() {
    expect(&[
        ("classes.php", CLASSES),
        (
            "use.php",
            r"/** @template T
 * @param T[] $all
 * @return T */ function first(array $all) { return $all[0]; }
function fail(): never { exit; }
class Ends { /** @return never */ function stop() { exit; } final function end(): never { exit; } }
function f(?Child $child, Ends $ends, $any) { //= Child# Ends#
    $one = new Child;                        //= Child#
    $child?->next->look($one = new Other);   //= Base#$next. look? Other#
    $one->run();                             //= Base#run().|Child#run().
    $one = new Child; $any ??= ($one = new Other); $one->run(); //= Child# Other# Base#run().|Child#run().
    $one = new Child; if ($any) { $one = new Other; $any ??= throw new Exception; } $one->run(); //= Child# Other# Base#run().|Child#run().
    $one = new Child; if ($any) { $one = new Other; first([]); } $one->run(); //= Child# Other# first(). Base#run().|Child#run().
    $one = new Child; if ($any) { $one = new Other; $f = fail(...); } $one->run(); //= Child# Other# fail(). Base#run().|Child#run().
    $one = new Child; if ($any) { $one = new Other; $ends->stop(); } $one->run(); //= Child# Other# Ends#stop(). Base#run().|Child#run().
    $one = new Child; if ($any) { $one = new Other; $ends->end(); } $one->run(); //= Child# Other# Ends#end(). Child#run().
    $one = new Child; if ($any) { $one = new Other; fail(); } $one->run(); //= Child# Other# fail(). Child#run().
    while (1) { try { if ($any) break; } finally { $one = new Other; } $one = new Child; } //= Other# Child#
    $one->run();                             //= Base#run().|Child#run().
}
",
        ),
    ]);
}

/// Arrow functions capture reads by value; assignments bind locally.
#[test]
fn arrow_functions_have_variables_of_their_own() {
    let text = "<?php function f($a, $b) { fn($a) => $a + $b + ($b = 1) + $b; echo $a, $b; }";
    let texts = check::Texts::from([("a.php".to_owned(), text.to_owned())]);
    let run = check::run(&Php, &texts, None);
    let mut symbols = Vec::new();
    let found = run.documents["a.php"].occurrences.iter().map(|one| {
        let symbols = &mut symbols;
        let known = symbols.iter().position(|known| *known == one.symbol);
        known.unwrap_or_else(|| {
            symbols.push(one.symbol);
            symbols.len() - 1
        })
    });
    // Occurrence order distinguishes captured reads from writes to the arrow's own locals.
    assert_eq!(found.collect::<Vec<_>>(), [0, 1, 2, 3, 4, 4, 3, 5, 5, 2, 3]);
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
make(Other::class)->other(); make($x)->run(); //= make(). Other# Other#other(). make(). x? run?
get()->other(); get(true)[0]->look();        //= get(). Other#other(). get(). look?
/** @var Other $x */
$x->other();                                 //= x? Other#other().
",
        ),
    ]);
}

/// The missing hierarchy prevents proving that PHPDoc's `A` satisfies native `B`.
#[test]
fn code_says_which_types_of_a_comment_count() {
    expect(&[(
        "a.php",
        r"class A extends \Vendor\Base { function run() {} } class B extends \Vendor\Base { function run() {} }
/** @param A|B $x */ function f(B $x) { $x->run(); } //= A# B# B# B#run().
/** @param callable(A|B|null): mixed $f */ function g($f) {} g(fn (B $x) => $x->run()); //= A# B# g(). B# B#run().
/** @param A $x */ function h(B $x) { $x->run(); }  //= A# B# A#run().
",
    )]);
}

#[test]
fn functions_of_php_hand_on_what_they_get() {
    expect(&[
        ("classes.php", CLASSES),
        (
            "use.php",
            r"/** @var array<string, Child> $all */
array_map(fn($one) => $one->run(), $all)['a']->look(); //= Child#run(). all? Sees#look().
array_values(array_filter($all, fn($one) => $one->look()))[0]->look(); //= all? Sees#look(). Sees#look().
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

/// Trait adaptations and the consuming class determine method visibility.
#[test]
fn classes_change_what_they_get_from_traits() {
    expect(&[
        (
            "traits.php",
            r"trait One { public function a() { self::b(); self::c(); } static function b() {} static function c() {} } //= One#b(). c?
trait Inner { function d() {} }
trait Two { use Inner; abstract function d(); } //= Inner#
",
        ),
        (
            "classes.php",
            r"class Base { function d() {} function __call($name, $values) {} }
class Hides extends Base { use One { a as private; b as protected e; } private static function c() {} } //= Base# One# One#a(). One#b().
class Below extends Hides { function f() { $this->a(); $this->b(); $this->e(); } } //= Hides# a? One#b(). One#b().
class Shows { use Hidden { a as public; } } //= Hidden# Hidden#a().
trait Hidden { private function a() {} }
class Asks extends Base { use Two; }         //= Base# Two#
(new Hides)->a(); (new Hides)->b(); (new Hides)->e(); (new Below)->c(); //= Hides# a? Hides# One#b(). Hides# e? Below# c?
(new Shows)->a(); (new Asks)->d();           //= Shows# Hidden#a(). Asks# Base#d().
",
        ),
    ]);
}

/// A subclass annotation can refine a type without changing the declaring parent.
#[test]
fn comments_describe_what_a_parent_has() {
    expect(&[
        (
            "classes.php",
            r"class Item { function own() {} }
class Show { protected $item; function get() { return $this->item; } }
/** @property Item $item
 * @method self::ONE|Item get() */
class ShowItem extends Show { function f() { $this->item->own(); $this->get(); } } //= Show# Show#$item. Item#own(). Show#get().
class Last extends ShowItem { function f() { $this->item->own(); } } //= ShowItem# Show#$item. Item#own().
class Real extends ShowItem { public $item; function f() { $this->item; } } //= ShowItem# Real#$item.
class Shut { private $item; }
/** @property Item $item */
class Opens extends Shut { function f() { $this->item->own(); } } //= Shut# Opens#$item. Item#own().
class Row { protected $item; function __get($name) {} }
/** @property Item $item */
class ItemRow extends Row {}                 //= Row#
(new ItemRow)->item->own();                  //= ItemRow# ItemRow#$item. Item#own().
",
        ),
        (
            "use.php",
            "(new Show)->get(); (new ShowItem)->get(); //= Show# Show#get(). ShowItem# Show#get().",
        ),
    ]);
}

/// A concrete trait method satisfies another trait's requirement in either import order.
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

#[test]
fn named_constructor_arguments_reference_only_promoted_properties() {
    expect(&[
        (
            "filters.php",
            r"namespace App;
class Filters {
    public $ordinary;
    function __construct($ordinary = null, private bool $bookmarked = false, public $callback = null) {}
    function read() { return $this->bookmarked; } //= App/Filters#$bookmarked.
    function set($bookmarked) {}
}
class Inherited extends Filters { public $bookmarked; }
class Changed extends Filters { function __construct($bookmarked) {} }
class Ambiguous {
    function __construct(public $bookmarked) {}
    function __construct($bookmarked) {}
}
",
        ),
        (
            "use.php",
            r"use App\Filters as Options;
function choose($bookmarked) { return $bookmarked; }
$filters = new Options(                         //= App/Filters#|App/Filters#__construct().
    bookmarked: choose(bookmarked: true),       //= App/Filters#$bookmarked. choose().
    ordinary: false,                            //=
    callback: fn() => true,                     //= App/Filters#$callback.
);
$filters->set(bookmarked: true);                //= App/Filters#set().
new Options(null, true);                        //= App/Filters#|App/Filters#__construct().
new Options(Bookmarked: true);                  //= App/Filters#|App/Filters#__construct().
new App\Inherited(bookmarked: true);            //= App/Filters#__construct().|App/Inherited# App/Filters#$bookmarked.
new App\Changed(bookmarked: true);              //= App/Changed#|App/Changed#__construct().
new App\Ambiguous(bookmarked: true);            //= App/Ambiguous#
$class = Options::class;
new $class(bookmarked: true);                   //=
",
        ),
    ]);
}

/// PHP 8.4–8.6 syntax and contextual keywords used as identifiers.
#[test]
fn new_syntax_is_known() {
    expect(&[
        (
            "class.php",
            r"class A {
    function __construct(private(set) A $a, final A $b, private(set) protected A $c, private A $d) {} //= A# A# A# A#
    function run(): A { return $this; }      //= A#
    function list(): A { return $this; }     //= A#
    const A PRINT = new A;                   //= A# A#|A#__construct().
}
function f(A $a, int $status): A { return $a; } //= A# A#
",
        ),
        (
            "use.php",
            r"function g(A $x) {                           //= A#
    $x->a->run(); $x->b->run();              //= A#$a. A#run(). A#$b. A#run().
    $x->c; $x->d;                            //= A#$c. A#$d.
    f(?, 1)->run();                          //= f(). run?
    $p = f($x, ?); $p(1)->run();             //= f(). A#run().
    $q = $x->run(status: ?); $q()->run();    //= A#run(). A#run().
    $b = clone($x, ['a' => $x]); $b->run();  //= A#run().
    $b = clone(object: $x); $b->run();       //= A#run().
    $b = clone(withProperties: [], object: $x); $b->run(); //= A#run().
    $b = clone(...); $b->run();              //= run?
    $x->list()->run(); A::PRINT->run();      //= A#list(). A#run(). A# A#PRINT. A#run().
    if (!$x) { $x = null; exit(status: 1); }
    $x->run();                               //= A#run().
}
",
        ),
        (
            "traits.php",
            r"trait One { function m(): A {} } trait Two { function m(): A {} } trait Three { function m(): A {} } //= A# A# A#
class User { use One, Two, Three { One::m insteadof \Two, Three; One::m as list; One::m as final; } } //= One# Two# Three# One# One#m(). Two# Three# One# One#m(). One# One#m().
(new User)->m()->run(); (new User)->list(); //= User# One#m(). A#run(). User# One#m().
__halt_compiler(); new A;
",
        ),
    ]);
}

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

#[test]
fn names_are_open_when_code_is_only_half_typed() {
    expect(&[
        (
            "base.php",
            "interface Runs { function stop(); } class Base { function run() {} function stay() {} } function late() {}",
        ),
        (
            "class.php",
            r"class Half extends Base implements Runs {
    use
    public function run() {}
    function stop() {}
}
function helper() {}",
        ),
        (
            "trait.php",
            r"trait Part { function a() {} public function b( }
class User extends Base { use Part; }        //= Base# Part#",
        ),
        (
            "function.php",
            "class Lost extends Base { public function a(array $b = [
 function late() {}",
        ),
        (
            "use.php",
            r"$half = new Half; $half->stop();             //= Half# Half#stop().
$half->run(); $half->stay();                 //= run? stay?
$user = new User; $user->a(); $user->stay(); //= User# Part#a(). stay?
new Lost; (new Lost)->run(); late(); helper(); //= Lost# Lost# run? late? helper().
",
        ),
        (
            "body.php",
            r"function f(Base $base, User $user) {          //= Base# User#
    $base->run();                            //= Base#run().
    if ($user) { $base->run(; $base = $user; }
    $base->stay();                           //= stay?
}
function g(Base $base) { $base->run(); }     //= Base# Base#run().
",
        ),
        (
            // The malformed trait could supply a private Above::c() ahead of Below::c().
            "above.php",
            r"class Above { use Part; function f(Below $below) { $below->c(); } } //= Part# Below# c?
class Below extends Above { function c() {} }                       //= Above#
",
        ),
    ]);
}

/// An inaccessible method can trigger `__call` instead of a direct link.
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
