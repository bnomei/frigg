//! Code that is nested deeper than anybody writes it.

use frigg_scip::check;
use frigg_scip_php::Php;

/// Classes that have the same names for different things. `A` is what a wrong link leads to.
const CLASSES: &str = "<?php
class A {
    public A $next;
    public ?A $maybe = null;
    /** @var A[] */ public array $all = [];
    public function run(): A { return $this; }
    public function other(): B { return new B; }
    public function to(callable $then): static { return $this; }
}
class B extends A {
    /** @var B */ public A $next; // of B
    /** @var ?B */ public ?A $maybe = null; // of B
    /** @var B[] */ public array $all = []; // of B
    public function run(): B { return $this; } // of B
    public function other(): B { return $this; } // of B
}
/** @template T */
class Box {
    /** @param T $value */ public function __construct(public $value) {}
    /** @return T */ public function get() { return $this->value; }
    /** @return Box<Box<T>> */ public function wrap(): Box { return new Box($this); }
    public function run(): self { return $this; } // of Box
}
/** @template T of A
 * @param T $value
 * @return T */
function same(A $value): A { return $value; }
function plain(mixed $value): mixed { return $value; }
";

/// Checks code in which `open` and `close` are repeated around `inner`. The parts are `before`,
/// `open`, `inner`, `close` and `after`.
///
/// All of them are in one project, because each one takes a while. So a name has to lead to the
/// same in all of them.
#[track_caller]
fn nested(cases: &[[&str; 5]]) {
    check::nesting(&Php, |depth| {
        let cases =
            cases
                .iter()
                .enumerate()
                .map(|(number, [before, open, inner, close, after])| {
                    let (open, close) = (open.repeat(depth), close.repeat(depth));
                    file(number, &format!("{before}\n{open}{inner}{close}{after}"))
                });
        cases
            .chain([("classes.php".to_owned(), CLASSES.to_owned())])
            .collect()
    });
}

/// A file with a namespace of its own.
fn file(number: usize, code: &str) -> (String, String) {
    let names = "use A, B, Box; use function same, plain;";
    (
        format!("code{number}.php"),
        format!("<?php namespace N{number}; {names}\n{code}\n"),
    )
}

/// Everything here is a `B`.
#[test]
fn expressions() {
    nested(&[
        ["", "(", "new B", ")->next", "->run();"],
        ["", "(", "new B", ")->run()", "->next;"],
        ["", "(", "new B", ")?->maybe", "->run();"],
        ["", "", "(new B)", "->next", "->run();"],
        ["", "", "(new B)", "->next->run()", "->run();"],
        ["", "same(", "new B", ")", "->run();"],
        ["", "same(", "new B", "->next)", "->run();"],
        ["", "[", "new B", "]", "[0]->run();"],
        ["", "[", "new B", "][0]", "->run();"],
        ["", "(new B)->to(", "new B", "->run())", "->run();"],
        ["", "(", "$x = new B\n", ")->next", "->run(); $x->run();"],
        ["", "(clone ", "new B", ")", "->run();"],
        ["", "(true ? new B : ", "new B", ")", "->run();"],
        ["", "(true ? ", "new B", " : new B)", "->run();"],
        ["", "($x ?? ", "new B", ")", "->run();"],
        ["", "match (true) { default => ", "new B", " }", "->run();"],
        ["", "(fn() => ", "new B", ")()", "->run();"],
        ["", "(function () { return ", "new B", "; })()", "->run();"],
        [
            "",
            "(static function () use ($x) { $x = ",
            "new B",
            "; $x->run(); return $x; })()",
            ";",
        ],
        ["", "(new Box(", "new B", "))->value->next", "->run();"],
        ["", "1 + (", "(new B)->run()", ")", ";"],
        ["", "print(", "(new B)->run()", ")", ";"],
        ["", "\"{$x[", "(new B)->run()", "]}\"", ";"],
        ["", "$x[", "(new B)->run()", "]", ";"],
        ["", "(yield ", "(new B)->run()", ")", ";"],
        ["", "[...", "[new B]", "]", "[0]->run();"],
        ["", "plain(value: ", "(new B)->run()", ")", ";"],
        [
            "",
            "(new class(",
            "(new B)->run()",
            ") extends B {})->next",
            "->run();",
        ],
        ["", "(", "new B", " |> same(...))", "->run();"],
    ]);
    // Without the last one it is another box.
    nested(&[["", "(new Box(", "new B", "))->get()", "->run();"]]);
}

/// What code changes is not known behind it if the code is not.
#[test]
fn variables() {
    // Everything that `$x` becomes makes it an `A` in the end, and `$y` stays a `B`.
    let before = "function f(A $x, A $y) { $x = new B; $y = new B;";
    nested(&[
        [
            before,
            "(",
            "$x = new A",
            ")",
            "; $x->run(); $y->other(); }",
        ],
        [
            before,
            "[",
            "$x, $y",
            "]",
            " = plain(1); $x->run(); $y->other(); }",
        ],
        [
            before,
            "if ($x) { ",
            "$x = new A;",
            " }",
            " $x->run(); $y->other(); }",
        ],
        [
            before,
            "plain(",
            "$x = new A",
            ")",
            "; $x->run(); $y->other(); }",
        ],
        [
            before,
            "{",
            "$x = new A;",
            "}",
            " $x->run(); $y->other(); }",
        ],
        [
            before,
            "while ($x->next) { $x->run(); ",
            "$x = new A;",
            " }",
            " $x->run(); }",
        ],
        [
            before,
            "do { $x->run(); ",
            "$x = new A;",
            " } while ($x->next);",
            " $x->run(); }",
        ],
        [
            before,
            "switch (1) { case 1: ",
            "$x = new A;",
            " }",
            " $x->run(); }",
        ],
        [
            before,
            "try { ",
            "$x = new A;",
            " } catch (A $z) { $x->run(); }",
            " $y->other(); }",
        ],
        [
            before,
            "if ($x) { $y->other(); } else ",
            "{ $x = new A; }",
            "",
            " $x->run(); }",
        ],
        [
            before,
            "try { ",
            "$y->maybe = new A;",
            " } finally { $y->maybe->run(); }",
            " }",
        ],
    ]);
    // Everything is a `B`.
    nested(&[
        [
            before,
            "foreach ($x->all as $x) { ",
            "$x->run();",
            " $x->run(); }",
            " $x->run(); }",
        ],
        [
            before,
            "for ($x = $x->next; $x; $x = $x->next) { ",
            "$x->run();",
            " $x->run(); }",
            " }",
        ],
        [before, "try { ", "", " } catch (B $y) { $y->run(); }", " }"],
        [
            "function f(A $x) {",
            "(",
            "$x",
            ") instanceof B && $x->run()",
            "; }",
        ],
        [
            "function f() { $x = [];",
            "$x[",
            "0",
            "]",
            " = new B; $x[0]->run(); }",
        ],
    ]);
    nested(&[[
        "function f(A $x) {",
        "if ($x) { ",
        "$x = new B;",
        " $x->run(); }",
        " $x->next; }",
    ]]);
}

/// The way to a value is as long as the code likes.
#[test]
fn paths() {
    check::nesting(&Php, |depth| {
        let steps = ["->next", "?->maybe", "->all[0]", "->run()"]
            .iter()
            .enumerate();
        let files = steps.map(|(number, step)| {
            let way = format!("$x{}", step.repeat(depth));
            let code = format!(
                "function f(A $x) {{\n  if ({way} instanceof B) {{ {way}->other(); }}\n  \
                 {way} = new B; {way}->other();\n}}"
            );
            file(number, &code)
        });
        files
            .chain([("classes.php".to_owned(), CLASSES.to_owned())])
            .collect()
    });
}

/// `$x` is a `B` where the condition holds, and otherwise it is what it was before.
#[test]
fn conditions() {
    let mut cases = Vec::new();
    for [open, close] in [
        ["!(!(", "))"],
        ["(", ")"],
        ["true && (", ")"],
        ["(", ") && true"],
        ["(", " and true)"],
        ["!(!", " || false)"],
        ["(false || ", ")"],
    ] {
        for inner in [
            "($x instanceof B)",
            "(is_a($x, B::class))",
            "($x::class === B::class)",
        ] {
            let after = ") { $x->run(); return; } $x->next; }";
            cases.push(["function f(A $x) { if (", open, inner, close, after]);
        }
        cases.push([
            "function f(A $x) { if (",
            open,
            "($x = new B)",
            close,
            ") { $x->run(); } }",
        ]);
    }
    cases.push([
        "function f(A $x) { while (",
        "(",
        "$x = new B",
        ")",
        ") { $x->run(); } }",
    ]);
    cases.push([
        "function f(A $x) { assert(",
        "(",
        "$x instanceof B",
        ")",
        "); $x->run(); }",
    ]);
    nested(&cases);
}

#[test]
fn declarations() {
    let mut cases = Vec::new();
    for [open, inner, close] in [
        ["function f() { ", "", " (new B)->run(); }"],
        [
            "class C { function to() { ",
            "",
            " $this->to(); (new B)->run(); } }",
        ],
        [
            "new class extends B { function f() { ",
            "",
            " $this->run(); } };",
        ],
        [
            "new class extends B { function f() { $x = ",
            "new B",
            "; $x->run(); } }",
        ],
        [
            "#[A(new class { ",
            "",
            " function f(): B { return new B; } })] class C {}",
        ],
        [
            "function () { $x = new B; $y = ",
            "new B",
            "; $x->run(); $y->run(); }",
        ],
        [
            "function f(A $x = new class { ",
            "",
            " function f(B $x) { $x->run(); } }) {}",
        ],
        [
            "/** @var B $x */ if ($x) { ",
            "",
            " /** @var B $y */ $y->run(); $x->run(); }",
        ],
    ] {
        cases.push(["", open, inner, close, ";"]);
        cases.push(["function g(A $x) {", open, inner, close, "; $x->next; }"]);
    }
    let hooks = [
        "class C { function __construct(",
        "public B $x {\nset(",
        "",
        ") { $x->run(); } }",
        ") {} }",
    ];
    cases.push(hooks);
    nested(&cases);
}

/// Comments have types that are nested too. Everything is a `B`.
#[test]
fn types_in_comments() {
    let types = [
        ("(", ")", ""),
        ("?(", ")", ""),
        ("(null|", ")", ""),
        ("Box<", ">", "->value"),
        ("array<int, ", ">", "[0]"),
        ("array{a: ", "}", "['a']"),
        ("", "[]", "[0]"),
        ("callable(): ", "", "()"),
        ("callable(", "): B", "()"),
        ("Closure(): (", ")", "()"),
        ("($x is A ? ", " : B)", ""),
        ("($x is A ? B : ", ")", ""),
        ("A&(", ")", ""),
    ];
    check::nesting(&Php, |depth| {
        let files = types
            .iter()
            .enumerate()
            .map(|(number, (open, close, way))| {
                let ty = format!("{}B{}", open.repeat(depth), close.repeat(depth));
                let (native, result) = if way.is_empty() {
                    ("A ", ": A")
                } else {
                    ("", "")
                };
                let code = format!(
                    "/** @param {ty} $x\n * @return {ty} the B */\n\
                 function f({native}$x){result} {{ $x{way}->run(); }}\n\
                 f(new B){way}->run();\n\
                 /** @var {ty} $y */\n $y{way}->run();\n\
                 class C {{ /** @var {ty} */ public {native}$x; \
                 function f() {{ $this->x{way}->run(); }} }}"
                );
                file(number, &code)
            });
        files
            .chain([("classes.php".to_owned(), CLASSES.to_owned())])
            .collect()
    });
}

/// Templates with one thing inside of another. Everything is a `B`, except for `$y`.
#[test]
fn templates() {
    let cases = [
        [
            "@if (true)\n",
            "{{ $x->run() }}",
            "@endif\n",
            "{{ $x->next }}",
        ],
        [
            "@if ($x) {{ $x->run() }} @else\n",
            "@php($y = new A)",
            "@endif\n",
            "{{ $y->run() }}",
        ],
        [
            "@foreach ($x->all as $x)\n",
            "{{ $x->run() }}",
            "{{ $x->run() }}@endforeach\n",
            "{{ $x->run() }}",
        ],
        [
            "@forelse ([] as $z)\n",
            "@php($y = new A)",
            "@empty {{ $x->run() }} @endforelse\n",
            "{{ $y->run() }}",
        ],
        [
            "@switch(1) @case(1)\n",
            "@php($y = new A)",
            "@break @endswitch\n",
            "{{ $y->run() }}",
        ],
        [
            "@section('a')\n",
            "{{ $x->run() }}",
            "@endsection\n",
            "{{ $x->next }}",
        ],
        ["{{ ", "", "}}", " {{ $x->run() }}"],
        ["@if(", "$x->run()", ")", " {{ $x->run() }}"],
        ["{{ $x->run(", "$x->run()", ") }}", " {{ $x->run() }}"],
        [
            "<!-- <script>",
            "{{ $x->run() }}",
            "</script> -->",
            " {{ $x->run() }}",
        ],
        [
            "<x-box>\n",
            "{{ $x->run() }}",
            "</x-box>\n",
            "{{ $x->next }}",
        ],
        [
            "<x-box :a=\"$x->run()\"\n",
            "{{ $x->run() }}",
            ">",
            "{{ $x->next }}",
        ],
        ["<p class=\"@if($x)", "{{ $x->run() }}", "@endif\">", ""],
        ["@php(", "$y = new A\n", ")", " {{ $y->run() }}"],
    ];
    check::nesting(&Php, |depth| {
        let cases = cases.iter().enumerate();
        let cases = cases.map(|(number, [open, inner, close, after])| {
            let (open, close) = (open.repeat(depth), close.repeat(depth));
            let before = "{{-- @var B $x\n * @var B $y --}}\n";
            (
                format!("resources/views/part{number}.blade.php"),
                format!("{before}{open}{inner}{close}\n{after}\n"),
            )
        });
        cases
            .chain([
                ("classes.php".to_owned(), CLASSES.to_owned()),
                (
                    "resources/views/components/box.blade.php".to_owned(),
                    String::new(),
                ),
            ])
            .collect()
    });
}

/// Classes can be made from many others. Then nobody knows what the last one has.
#[test]
fn long_lines_of_parents() {
    for (first, next, uses) in [
        ("class C0 extends B {}", "class C1 extends C0 {}", ""),
        (
            "trait C0 { function run() {} }",
            "trait C1 { use C0; }",
            "use C1;",
        ),
        (
            "interface C0 { function run(); }",
            "interface C1 extends C0 {}",
            "",
        ),
        ("class C0 extends B {}", "class_alias(C0::class, 'C1');", ""),
        (
            "/** @mixin B */ class C0 { function __call($a, $b) {} }",
            "class C1 extends C0 {}",
            "",
        ),
    ] {
        let resolve = |depth: usize| {
            let mut code = format!("<?php {first}\n");
            for number in 1..=depth {
                let before = format!("C{}", number - 1);
                let line = next
                    .replace("C1", &format!("X{number}"))
                    .replace("C0", &before);
                code += &(line.replace('X', "C") + "\n");
            }
            let uses = uses.replace("C1", &format!("C{depth}"));
            code += &format!(
                "abstract class Last extends A {{ {uses} }}\n\
                 function f(C{depth} $x, Last $y) {{\n$x->run();\n$y->run(); }}\n"
            );
            let files = [("classes.php", CLASSES.to_owned()), ("code.php", code)];
            let files = files
                .into_iter()
                .map(|(path, text)| (path.to_owned(), text));
            let run = check::run(&Php, &files.collect(), None);
            let text = run.documents["code.php"].to_string();
            let links = text.lines().filter_map(|line| {
                let (place, symbol) = line.split_once(" -> ")?;
                let line = place.split_once(':')?.0.parse::<usize>().ok()?;
                let is_method = symbol.ends_with("run().") || symbol.ends_with(" run.");
                (line > depth + 3 && is_method).then(|| symbol.to_owned())
            });
            links.collect::<Vec<_>>()
        };
        let few = resolve(3);
        assert_eq!(few.len(), 2, "{next}: {few:?}");
        for depth in [100, 498, 499, 500, 501, 502, 5_000] {
            let many = resolve(depth);
            for (one, other) in few.iter().zip(&many) {
                let is_open = other == "frigg open php . run.";
                assert!(
                    is_open || one == other,
                    "{next}: {many:?} and not {few:?} at {depth}"
                );
            }
        }
    }
}
