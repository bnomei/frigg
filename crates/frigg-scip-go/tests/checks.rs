//! That a run which continues says the same as a fresh one, and that no input breaks a run.

use frigg_scip::check::{self, Texts};
use frigg_scip_go::Go;

/// Everything that one file can learn from another has some variants here.
const PARTS: &[(&str, &[&[&str]])] = &[
    (
        "go.mod",
        &[
            &["module example.com/app\n", "module example.com/other\n"],
            &[
                "replace example.com/lib => ./lib\n",
                "replace example.com/lib => ./fork\n",
            ],
        ],
    ),
    (
        "go.work",
        &[
            &["use .\n", "use (\n.\n./lib\n)\n"],
            &["replace example.com/lib => ./fork\n"],
        ],
    ),
    (
        "lib/go.mod",
        &[&["module example.com/lib\n", "module example.com/app/lib\n"]],
    ),
    (
        "app.go",
        &[
            &[
                "//go:build linux\n\n",
                "//go:build tool\n\n",
                "// +build !linux\n\n",
            ],
            &["package app\n", "package main\n"],
            &[
                "import \"example.com/lib\"\n",
                "import . \"example.com/lib\"\n",
            ],
            &[
                "import l \"example.com/app/lib\"\n",
                "import \"example.org/ven\"\n",
            ],
            &["import \"sync/atomic\"\n"],
            &[
                "type Local struct{ lib.Shape; own Size }\n",
                "type Local struct{ *Inner; Shape }\n",
                "type Local = lib.Shape\n",
                "type Local lib.Shape\n",
            ],
            &[
                "func (l *Local) Draw() Size { return l.own }\n",
                "func (Local) Draw() {}\n",
            ],
            &["func use(one Local) {\n"],
            &[
                "one.Draw().Width.Get()\none.Name.Grow()\n",
                "one.Grow(1).Name.Draw()\n",
            ],
            &[
                "lib.Make(one).First().Draw()\n",
                "Make(one, lib.Limit).First().Name.Grow()\n",
            ],
            &["for i, each := range lib.All { each.Name.Draw(); _ = i }\n"],
            &["var a [lib.Limit]Size; var b [2]Size; a = b\n a[0].Width.Get()\n"],
            &["ven.Get().Draw(); helper(); lib.Shape{Name: 1, Width: 2}.Grow(2).Draw()\n"],
            &["var v atomic.Pointer[lib.Shape]; v.Load().Grow(1).Name.Get()\n"],
            &["}\n"],
        ],
    ),
    (
        "more.go",
        &[
            &["//go:build windows\n\n", "//go:build !linux\n\n"],
            &["package app\n", "package main\n", "package app_test\n"],
            &["import . \"example.com/lib\"\n"],
            &[
                "type Size struct{ Width Inner }\n",
                "type Size interface{ Get() Size }\n",
                "type Size struct {\n\tWidth Inner\n",
            ],
            &[
                "type Inner struct{ own Size }\n",
                "type Inner = Size\n",
                "type Inner Size\n",
            ],
            &[
                "func (Inner) Get() Inner\n",
                "func (i Inner) Grow(int) Local { return i.own }\n",
            ],
            &["func helper() {}\n", "var helper = use\n"],
            &[
                "type Shape struct{ own Size }\n",
                "type Drawer interface{ Draw() Size }\n",
            ],
        ],
    ),
    (
        "app_test.go",
        &[
            &["package app\n", "package app_test\n"],
            &["import app \"example.com/app\"\n"],
            &["func helper() {}\n", "type Size struct{}\n"],
            &[
                "type Drawer interface{ Draw() app.Size }\n",
                "type Tested struct{ Local }\n",
            ],
            &["func (*Local) Get() Size { return Size{} }\n"],
            &["func check(d Drawer) { d.Draw().Width.Get(); use(app.Local{}) }\n"],
        ],
    ),
    (
        "lib/lib.go",
        &[
            &["package lib\n", "package other\n"],
            &[
                "const Limit = 2\n",
                "const (\nZero = iota\nLimit\n)\n",
                "var Limit int\n",
            ],
            &[
                "type Shape struct{ Name Size }\n",
                "type Shape struct{ Base[Size] }\n",
            ],
            &[
                "type Size struct{ Width *Shape }\n",
                "type Size = *Shape\n",
                "type Size Shape\n",
            ],
            &[
                "func (s *Shape) Grow(by int) Size { return s.Name }\n",
                "func (s Shape) Grow() *Shape { return s.Name.Grow() }\n",
            ],
            &[
                "type Grower interface{ Grow(int) Size }\n",
                "type Grower interface{ Drawer }\n",
                "type Grower interface {\n\tDrawer\n\tGrow.\n}\n",
            ],
            &["func Make[T any, N int](of T, _ N) *List[T] { return nil }\n"],
            &["func Make(of any) *List[Shape] { return nil }\n"],
        ],
    ),
    (
        "lib/list.go",
        &[
            &["//go:build !tool\n\n"],
            &["package lib\n"],
            &[
                "type List[T any] struct{ first T }\n",
                "type List[T Grower] []T\n",
            ],
            &[
                "func (l *List[E]) First() E { return l.first }\n",
                "func (l List[T]) First() {}\n",
            ],
            &[
                "type Base[T any] struct{ Name T }\n",
                "type Base[T any] interface{ Get() T }\n",
            ],
            &[
                "func (b *Base[T]) Draw() T { return b.Name }\n",
                "func (b *Base[T]) Dr\n",
            ],
            &[
                "var All = map[string]Shape{}\n",
                "var All = []Size{}\n",
                "var All = Make(0)\n",
            ],
            &[
                "type Drawer interface{ Draw() Size }\n",
                "type Drawer Grower\n",
            ],
        ],
    ),
    (
        "fork/fork.go",
        &[
            &["package lib\n"],
            &["type Shape struct{ Name, Width int }\nconst Limit = 3\n"],
            &[
                "func (Shape) Grow(int) Shape\n",
                "func (Shape) Draw() int\n",
            ],
        ],
    ),
    (
        "vendor/example.org/ven/ven.go",
        &[
            &["package ven\n", "package renamed\n"],
            &["type Drawer interface{ Draw() }\n"],
            &["func Get() Drawer { return nil }\n"],
        ],
    ),
];

/// The first variant of every part.
fn project() -> Texts {
    let texts = PARTS.iter().map(|(path, parts)| {
        let text = parts.iter().map(|variants| variants[0]);
        ((*path).to_owned(), text.collect())
    });
    texts.collect()
}

#[test]
fn an_edit_leads_to_the_same_as_a_fresh_run() {
    check::edits(&Go, PARTS, 40);
}

#[test]
fn code_that_only_moves_changes_nothing_elsewhere() {
    check::moves(&Go, &project());
}

#[test]
fn an_unreadable_file_could_contain_anything() {
    check::unreadable_files(&Go, &project(), &[]);
}

#[test]
fn broken_code_and_states_are_survived() {
    check::broken_code(&Go, &project(), 60);
    check::broken_states(&Go, &project(), 60);
}

/// A project with one file, in which `code` has all the types it needs.
fn alone(code: &str) -> Texts {
    let types = "package app\n\
                 type T struct{ x T2; y *T; f func(T) T }\n\
                 type T2 struct{ x T; y *T2 }\n\
                 type y int\n\
                 type G[P any] struct{ x P; y *G[P] }\n\
                 func call[P any](one P) P { return one }\n\
                 func get(t T) T { return t }\n\
                 var x T\n";
    let texts = [
        ("go.mod", "module example.com/app\n"),
        ("a.go", &format!("{types}{code}")),
    ];
    Texts::from(texts.map(|(path, text)| (path.to_owned(), text.to_owned())))
}

/// Something with `open` before and `close` behind it, as often as `depth` says.
fn around(depth: usize, open: &str, inner: &str, close: &str) -> String {
    format!("{}{inner}{}", open.repeat(depth), close.repeat(depth))
}

#[test]
fn expressions_that_are_nested_too_deep_stay_open() {
    for (open, inner, close) in [
        ("(", "x.y", ").y"),
        ("call(", "x.y", ").y"),
        ("get(*&", "x", ").f(x)"),
        ("[]T{", "x", "}[0]"),
        ("func() T { return ", "x", " }().f(x)"),
        ("*&", "x", ""),
    ] {
        check::nesting(&Go, |depth| {
            alone(&format!(
                "func f() {{\n_ = {}\n}}\n",
                around(depth, open, inner, close)
            ))
        });
    }
}

#[test]
fn types_that_are_nested_too_deep_stay_open() {
    for (open, inner, close) in [
        ("*", "T", ""),
        ("[]", "T", ""),
        ("map[y]", "T", ""),
        ("G[", "T", "]"),
        ("func(", "T", ") T"),
        ("struct{ y; x ", "T", "}"),
        ("interface{ y() T; x() ", "T", "}"),
    ] {
        // The check compares the start of the line that declares something.
        let nested = |depth: usize| {
            let ty = around(depth, open, inner, close);
            format!("{:40}{ty}", "")
        };
        check::nesting(&Go, |depth| {
            alone(&format!(
                "func f(p {}) {{\n_ = p\nx.y = nil\n}}\n",
                nested(depth)
            ))
        });
        // In its place, other files would see it.
        check::nesting(&Go, |depth| {
            alone(&format!(
                "type D {}\nfunc f(p D) {{\n_ = p\nx.y = nil\n}}\n",
                nested(depth)
            ))
        });
    }
}

#[test]
fn statements_that_are_nested_too_deep_stay_open() {
    for (open, inner, close) in [
        ("{\nx := x.y\n", "_ = x.y\n", "x.y = x\n}\n"),
        ("if x := x.y; x.y != nil {\n", "_ = x.y\n", "x.y = x\n}\n"),
        ("for x := x.y; ; {\n", "_ = x.y\n", "x.y = x\n}\n"),
        (
            "switch x := x.y; {\ncase true:\n",
            "_ = x.y\n",
            "x.y = x\n}\n",
        ),
        ("func(x T) {\n", "_ = x.y\n", "}(*x.y)\n"),
        ("var _ = func(x T) {\n", "_ = x.y\n", "x.y = nil\n}\n"),
    ] {
        check::nesting(&Go, |depth| {
            alone(&format!(
                "func f() {{\n{}}}\n",
                around(depth, open, inner, close)
            ))
        });
    }
}
