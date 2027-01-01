//! Python link targets, including ambiguous bindings and external names.

use std::collections::BTreeMap;

use frigg_scip::Occurrence;
use frigg_scip::check::run;
use frigg_scip_python::Python;

/// Checks `<<name>>` positions in input order. `?` marks an open name and `local N`
/// a local definition on one-based line N. `-` accepts both outside and missing occurrences.
#[track_caller]
fn check(files: &[(&str, &str)], expected: &[&str]) {
    let mut wanted = Vec::new();
    let mut texts = BTreeMap::new();
    for (path, marked) in files {
        let mut text = String::new();
        for (index, part) in marked.split("<<").enumerate() {
            let (name, rest) = match index {
                0 => ("", part),
                _ => part.split_once(">>").expect("`<<` needs `>>`"),
            };
            if index > 0 {
                let line = text.matches('\n').count();
                let column = text.len() - text.rfind('\n').map_or(0, |at| at + 1);
                wanted.push((*path, line as u32, column as u32, name));
            }
            text.push_str(name);
            text.push_str(rest);
        }
        texts.insert((*path).to_owned(), text);
    }
    let run = run(&Python, &texts, None);
    let found = wanted.iter().map(|(path, line, column, name)| {
        let document = &run.documents[*path];
        let here = document.occurrences.iter().filter(|occurrence| {
            let place = occurrence.place;
            let symbol = &document.symbols[occurrence.symbol as usize];
            (place.start_line, place.start_column) == (*line, *column)
                && !symbol.starts_with("frigg outside ")
        });
        let all = here.map(|occurrence| {
            let symbol = document.symbols[occurrence.symbol as usize].as_str();
            if symbol.starts_with("local ") {
                let mut all = document.occurrences.iter();
                let is_same = |one: &&Occurrence| one.symbol == occurrence.symbol;
                let first = all.find(|one| is_same(one) && one.is_definition);
                let line = first.map(|first| first.place.start_line + 1);
                return format!("local {}", line.expect("a definition"));
            }
            let symbol = symbol.replace('`', "");
            match (symbol.starts_with("frigg open "), occurrence.is_definition) {
                (true, _) => "?".to_owned(),
                (_, true) => "defined".to_owned(),
                _ => symbol.trim_start_matches("frigg python . . ").to_owned(),
            }
        });
        let mut all = all.collect::<Vec<_>>();
        all.sort();
        let all = if all.is_empty() {
            "-".to_owned()
        } else {
            all.join(" ")
        };
        (format!("{path}:{} {name}", line + 1), all)
    });
    let found = found.collect::<Vec<_>>();
    for ((place, found), expected) in found.iter().zip(expected) {
        assert_eq!(found, expected, "{place}");
    }
    assert_eq!(found.len(), expected.len(), "the number of names");
}

/// Shared method spelling distinguishes receiver inference from name-only lookup.
const A_OR_B: &str = "class A:\n    def run(self): pass\nclass B:\n    def run(self): pass\n";

/// Prepends [`A_OR_B`]. Expected targets omit the path; ` | ` separates marked positions.
#[track_caller]
fn check_each(programs: &[(&str, &str)]) {
    for (text, expected) in programs {
        let expected = expected.split(" | ").map(|all| {
            let all = all.split(' ').map(|one| match one {
                "?" | "-" => one.to_owned(),
                _ => format!("a.py/{one}"),
            });
            all.collect::<Vec<_>>().join(" ")
        });
        let expected = expected.collect::<Vec<_>>();
        let expected = expected.iter().map(String::as_str).collect::<Vec<_>>();
        check(&[("a.py", &format!("{A_OR_B}{text}"))], &expected);
    }
}

#[test]
fn imports_find_modules_and_what_they_pass_on() {
    check(
        &[
            (
                "pkg/__init__.py",
                "from .shapes import Circle as Round\nfrom . import tools\n",
            ),
            (
                "pkg/shapes.py",
                "import json\nfrom os import path\nclass Circle: pass\ndef _hidden(): pass\n",
            ),
            (
                "pkg/tools/__init__.py",
                "__all__ = ['cut']\n__all__ += ['bend']\nfrom .hands import *\ndef cut(): pass\ndef saw(): pass\n",
            ),
            ("pkg/tools/hands.py", "def bend(): pass\ndef saw(): pass\n"),
            (
                "main.py",
                "import <<pkg>>.<<shapes>>\n\
                 import pkg.tools.hands as <<hands>>\n\
                 from <<pkg>> import <<Round>>, <<tools>>, <<missing>>\n\
                 from pkg.tools import *\n\
                 from pkg.shapes import *\n\
                 <<pkg>>.<<shapes>>.<<Circle>>\n\
                 <<pkg>>.<<tools>>.<<cut>>\n\
                 <<hands>>.<<bend>>()\n\
                 <<cut>>(); <<bend>>(); <<saw>>(); <<_hidden>>()\n\
                 <<Circle>>(); <<json>>.<<dumps>>\n",
            ),
        ],
        &[
            "pkg/__init__.py/",
            "pkg/shapes.py/",
            "pkg/tools/hands.py/",
            "pkg/__init__.py/",
            "pkg/shapes.py/Circle#",
            "pkg/tools/__init__.py/",
            "?",
            "pkg/__init__.py/",
            "pkg/shapes.py/",
            "pkg/shapes.py/Circle#",
            "pkg/__init__.py/",
            "pkg/tools/__init__.py/",
            "pkg/tools/__init__.py/cut().",
            "pkg/tools/hands.py/",
            "pkg/tools/hands.py/bend().",
            "pkg/tools/__init__.py/cut().",
            "pkg/tools/hands.py/bend().",
            // Explicit `__all__` and implicit underscore filtering both restrict star imports.
            "?",
            "?",
            "pkg/shapes.py/Circle#",
            "-",
            "-",
        ],
    );
}

#[test]
fn relative_imports_start_at_the_package_of_the_file() {
    check(
        &[
            ("app/__init__.py", ""),
            ("app/base.py", "class Base: pass\n"),
            (
                "app/sub/__init__.py",
                "from ..<<base>> import <<Base>>\nfrom . import <<leaf>>\n",
            ),
            ("app/sub/base.py", "class Other: pass\n"),
            (
                "app/sub/leaf.py",
                "from .<<base>> import <<Other>>\nfrom .. import <<base>>\nfrom .... import <<Base>>\nimport <<base>>\n",
            ),
        ],
        &[
            "app/base.py/",
            "app/base.py/Base#",
            "app/sub/leaf.py/",
            "app/sub/base.py/",
            "app/sub/base.py/Other#",
            "app/base.py/",
            // Relative import above the repository root.
            "?",
            // Absolute import, not a sibling lookup.
            "?",
        ],
    );
}

#[test]
fn modules_are_found_in_the_roots_of_every_package() {
    check(
        &[
            ("one/pyproject.toml", "[project]\nname = \"one\"\n"),
            ("one/src/first/__init__.py", "def start(): pass\n"),
            ("two/pyproject.toml", "[project]\nname = \"two\"\n"),
            (
                "two/src/second/__init__.py",
                "from <<first>> import <<start>>\nimport <<helpers>>\n",
            ),
            ("one/tests/helpers.py", "def help_one(): pass\n"),
            (
                "one/tests/test_it.py",
                "from helpers import <<help_one>>\nfrom second import <<start>>\n",
            ),
            ("two/tests/helpers.py", "def help_two(): pass\n"),
            ("two/tests/test_it.py", "from helpers import <<help_two>>\n"),
        ],
        &[
            "one/src/first/__init__.py/",
            "one/src/first/__init__.py/start().",
            // Equally ranked import roots.
            "?",
            "one/tests/helpers.py/help_one().",
            "one/src/first/__init__.py/start().",
            "two/tests/helpers.py/help_two().",
        ],
    );
}

#[test]
fn attributes_come_from_the_order_of_the_bases() {
    check(
        &[(
            "a.py",
            "class A:\n\
             \x20   size = 1\n\
             \x20   def run(self): pass\n\
             \x20   def only(self): pass\n\
             class B(A):\n\
             \x20   def run(self): super().<<run>>()\n\
             class C(A):\n\
             \x20   def run(self): self.<<only>>()\n\
             \x20   def other(self): self.<<run>>()\n\
             class D(B, C):\n\
             \x20   def go(self):\n\
             \x20       self.<<run>>()\n\
             \x20       self.<<other>>()\n\
             \x20       super(B, self).<<run>>()\n\
             \x20       self.<<size>>, D.<<size>>, self.<<missing>>\n\
             D().<<run>>()\n\
             D.<<run>>(D())\n",
        )],
        &[
            "a.py/A#run().",
            "a.py/A#only().",
            "a.py/C#run().",
            "a.py/B#run().",
            "a.py/C#other().",
            "a.py/A#run().",
            "a.py/A#size.",
            "a.py/A#size.",
            "-",
            "a.py/B#run().",
            "a.py/B#run().",
        ],
    );
}

#[test]
fn values_tell_the_types_of_variables_attributes_and_results() {
    check(
        &[(
            "a.py",
            "class Wheel:\n\
             \x20   def turn(self): return self\n\
             class Car:\n\
             \x20   spare = Wheel()\n\
             \x20   def __init__(self):\n\
             \x20       self.front = Wheel()\n\
             \x20       self.all = [Wheel() for _ in range(4)]\n\
             \x20       self.named = {'a': Wheel()}\n\
             \x20   @property\n\
             \x20   def back(self): return self.front\n\
             \x20   @classmethod\n\
             \x20   def make(cls): return cls()\n\
             \x20   @staticmethod\n\
             \x20   def wheel(): return Wheel()\n\
             \x20   def pair(self): return self.front, 1\n\
             def build(flag): return Car() if flag else None\n\
             car = build(1)\n\
             car.<<front>>.<<turn>>().<<turn>>()\n\
             car.<<back>>.<<turn>>()\n\
             car.<<spare>>.<<turn>>()\n\
             car.<<all>>[0].<<turn>>()\n\
             car.all[1:][0].<<turn>>()\n\
             car.all[1:].<<turn>>()\n\
             car.named['a'].<<turn>>()\n\
             Car.<<make>>().<<wheel>>().<<turn>>()\n\
             one, two = car.pair()\n\
             one.<<turn>>(); two.<<turn>>()\n\
             for each in car.all: each.<<turn>>()\n\
             for key, value in car.named.items(): value.<<turn>>(); key.<<turn>>()\n\
             [each.<<turn>>() for each in car.all if each.<<turn>>()]\n\
             (last := car.front).<<turn>>()\n\
             last.<<turn>>()\n",
        )],
        &[
            "a.py/Car#front.",
            "a.py/Wheel#turn().",
            "a.py/Wheel#turn().",
            "a.py/Car#back().",
            "a.py/Wheel#turn().",
            "a.py/Car#spare.",
            "a.py/Wheel#turn().",
            "a.py/Car#all.",
            "a.py/Wheel#turn().",
            "a.py/Wheel#turn().",
            // A list does not inherit its element's methods.
            "?",
            "a.py/Wheel#turn().",
            "a.py/Car#make().",
            "a.py/Car#wheel().",
            "a.py/Wheel#turn().",
            "a.py/Wheel#turn().",
            "?",
            "a.py/Wheel#turn().",
            "a.py/Wheel#turn().",
            "?",
            "a.py/Wheel#turn().",
            "a.py/Wheel#turn().",
            "a.py/Wheel#turn().",
            "a.py/Wheel#turn().",
        ],
    );
}

#[test]
fn annotations_tell_what_the_code_does_not() {
    check(
        &[
            (
                "a.py",
                "from __future__ import annotations\n\
             from typing import TYPE_CHECKING, Callable, Generic, Iterator, Optional, Protocol, Self, TypeVar, Union, cast\n\
             if TYPE_CHECKING:\n\
             \x20   from b import <<Late>>\n\
             T = TypeVar('T')\n\
             class Node:\n\
             \x20   next: Optional[<<Node>>]\n\
             \x20   late: '<<Late>>'\n\
             \x20   def copy(self) -> Self: ...\n\
             class Leaf(Node):\n\
             \x20   def fall(self): ...\n\
             class Box(Generic[T]):\n\
             \x20   def __init__(self, inner: T): self.inner = inner\n\
             \x20   def get(self) -> T: ...\n\
             class Runs(Protocol):\n\
             \x20   def run(self): ...\n\
             def first(all: list[T]) -> T: ...\n\
             def walk() -> Iterator[Node]: ...\n\
             def use(node: Node | None, both: Union[Node, 'Late'], make: Callable[[int], Node], runs: Runs, *more: Node, **named: Node):\n\
             \x20   node.<<next>>.<<next>>\n\
             \x20   node.<<late>>.<<ring>>()\n\
             \x20   both.<<ring>>()\n\
             \x20   make(1).<<next>>\n\
             \x20   runs.<<run>>()\n\
             \x20   more[0].<<next>>\n\
             \x20   named['x'].<<next>>\n\
             \x20   Leaf().copy().<<fall>>()\n\
             \x20   Box(Leaf()).get().<<fall>>()\n\
             \x20   Box(Leaf()).inner.<<fall>>()\n\
             \x20   first([Leaf()]).<<fall>>()\n\
             \x20   cast(Leaf, unknown()).<<fall>>()\n\
             \x20   for each in walk(): each.<<next>>\n",
            ),
            ("b.py", "class Late:\n    def ring(self): ...\n"),
        ],
        &[
            "b.py/Late#",
            "a.py/Node#",
            "b.py/Late#",
            "a.py/Node#next.",
            "a.py/Node#next.",
            "a.py/Node#late.",
            "b.py/Late#ring().",
            "b.py/Late#ring().",
            "a.py/Node#next.",
            "a.py/Runs#run().",
            "a.py/Node#next.",
            "a.py/Node#next.",
            "a.py/Leaf#fall().",
            "a.py/Leaf#fall().",
            "a.py/Leaf#fall().",
            "a.py/Leaf#fall().",
            "a.py/Leaf#fall().",
            "a.py/Node#next.",
        ],
    );
}

#[test]
fn an_unrelated_write_does_not_erase_a_typed_constructor_argument() {
    check(
        &[
            (
                "options.py",
                "from dataclasses import dataclass, field\n\
                 @dataclass\n\
                 class Options:\n\
                 \x20   metrics: bool = field(default=False)\n\
                 \x20   logging: bool = True\n\
                 class Other:\n\
                 \x20   metrics: bool = True\n",
            ),
            (
                "graph.py",
                "def rewrite(node): node.args = tuple(node.args)\n",
            ),
            (
                "trainer.py",
                "from options import Options, Other\n\
                 class Trainer:\n\
                 \x20   def __init__(self, options: Options | None = None):\n\
                 \x20       if options is None:\n\
                 \x20           options = Options()\n\
                 \x20       self.args = options\n\
                 \x20   def validate(self):\n\
                 \x20       args = self.args\n\
                 \x20       return args.<<metrics>>\n\
                 \x20   def evaluate(self): return self.args.<<metrics>> and self.args.<<logging>>\n\
                 class Untyped:\n\
                 \x20   def __init__(self): self.args = Options()\n\
                 \x20   def evaluate(self): return self.args.<<metrics>>\n\
                 class Reassigned:\n\
                 \x20   def __init__(self, options: Options): self.args = options\n\
                 \x20   def reset(self): self.args = Other()\n\
                 \x20   def evaluate(self): return self.args.<<metrics>>\n\
                 def prepare(args): args.update({})\n\
                 def unknown(args): return args.<<metrics>>\n",
            ),
        ],
        &[
            "options.py/Options#metrics.",
            "options.py/Options#metrics.",
            "options.py/Options#logging.",
            "?",
            "?",
            "?",
        ],
    );
}

#[test]
fn a_protocol_on_self_describes_the_host_without_hiding_mixin_methods() {
    check(
        &[
            (
                "host.py",
                "from typing import Any, Protocol\n\
                 class Host(Protocol):\n\
                 \x20   def __getattr__(self, name: str) -> Any: ...\n\
                 \x20   def forward(self): ...\n\
                 \x20   def shared(self): ...\n",
            ),
            (
                "generate.py",
                "from typing import TYPE_CHECKING\n\
                 if TYPE_CHECKING:\n\
                 \x20   from host import Host\n\
                 class Mixin:\n\
                 \x20   def prepare(self: 'Host'): ...\n\
                 \x20   def validate(self: 'Host', value): ...\n\
                 \x20   def shared(self): ...\n\
                 \x20   def generate(self: '<<Host>>', other: 'Host'):\n\
                 \x20       value = self.<<prepare>>()\n\
                 \x20       self.<<validate>>(value)\n\
                 \x20       self.<<forward>>(); self.<<shared>>()\n\
                 \x20       other.<<prepare>>()\n",
            ),
        ],
        &[
            "host.py/Host#",
            "generate.py/Mixin#prepare().",
            "generate.py/Mixin#validate().",
            "host.py/Host#forward().",
            "host.py/Host#shared().",
            "?",
        ],
    );
    check_each(&[(
        "from typing import Protocol\n\
         class Host(Protocol): pass\n\
         class Other(Protocol): pass\n\
         class Concrete(Host): pass\n\
         class Incomplete(Unknown, Protocol): pass\n\
         class Mixin:\n\
         \x20   def run(self): pass\n\
         \x20   if flag:\n\
         \x20       def maybe(self): pass\n\
         \x20   def conditional(self: Host): self.<<maybe>>()\n\
         \x20   def union(self: Host | Other): self.<<run>>()\n\
         \x20   def concrete(self: Concrete): self.<<run>>()\n\
         \x20   def incomplete(self: Incomplete): self.<<run>>()\n\
         \x20   @staticmethod\n\
         \x20   def plain(self: Host): self.<<run>>()\n\
         \x20   def rebound(self: Host):\n\
         \x20       self = B()\n\
         \x20       self.<<run>>()\n",
        "? | ? | ? | ? | ? | B#run().",
    )]);
}

#[test]
fn a_name_is_what_was_assigned_on_the_way_to_it() {
    check(
        &[(
            "a.py",
            "class A:\n\
             \x20   def run(self): ...\n\
             class B:\n\
             \x20   def run(self): ...\n\
             class C(A):\n\
             \x20   def run(self): ...\n\
             \x20   def more(self): ...\n\
             def flow(flag, one: A | B, other: A):\n\
             \x20   x = A()\n\
             \x20   x.<<run>>()\n\
             \x20   x = B()\n\
             \x20   x.<<run>>()\n\
             \x20   if flag:\n\
             \x20       x = A()\n\
             \x20       x.<<run>>()\n\
             \x20   x.<<run>>()\n\
             \x20   if isinstance(one, A):\n\
             \x20       one.<<run>>()\n\
             \x20   else:\n\
             \x20       one.<<run>>()\n\
             \x20   if not isinstance(one, B): return\n\
             \x20   one.<<run>>()\n\
             \x20   if type(other) is C: other.<<run>>()\n\
             \x20   if isinstance(other, (B, C)): other.<<more>>()\n\
             def loops(all):\n\
             \x20   y = None\n\
             \x20   while all():\n\
             \x20       y.<<run>>()\n\
             \x20       y = A()\n\
             \x20   try:\n\
             \x20       z = A()\n\
             \x20       z = B()\n\
             \x20   except ValueError:\n\
             \x20       z.<<run>>()\n\
             \x20       raise\n\
             \x20   z.<<run>>()\n\
             def same(one: A, two):\n\
             \x20   if type(one) is type(two): two.<<run>>()\n",
        )],
        &[
            "a.py/A#run().",
            "a.py/B#run().",
            "a.py/A#run().",
            "a.py/A#run(). a.py/B#run().",
            "a.py/A#run().",
            "a.py/B#run().",
            "a.py/B#run().",
            "a.py/C#run().",
            "a.py/C#more().",
            "a.py/A#run().",
            "a.py/A#run(). a.py/B#run().",
            "a.py/B#run().",
            "a.py/A#run().",
        ],
    );
}

#[test]
fn a_factory_choice_is_not_a_reference_to_each_implementation() {
    check(
        &[
            (
                "provider.py",
                "class Provider:\n\
                 \x20   def upload(self): pass\n\
                 \x20   def shared(self): pass\n\
                 class Local(Provider):\n\
                 \x20   @staticmethod\n\
                 \x20   def upload(): pass\n\
                 class Remote(Provider):\n\
                 \x20   def upload(self): Local.<<upload>>()\n\
                 class Cloud(Provider):\n\
                 \x20   def upload(self): pass\n\
                 class Archive(Provider):\n\
                 \x20   def upload(self): pass\n\
                 def choose(kind: str):\n\
                 \x20   if kind == 'local': store = Local()\n\
                 \x20   elif kind == 'remote': store = Remote()\n\
                 \x20   elif kind == 'cloud': store = Cloud()\n\
                 \x20   elif kind == 'archive': store = Archive()\n\
                 \x20   else: raise ValueError(kind)\n\
                 \x20   return store\n\
                 store = choose(setting)\n",
            ),
            (
                "use.py",
                "from provider import store, Local\n\
                 def send():\n\
                 \x20   submit(<<store>>.<<upload>>)\n\
                 \x20   store.<<upload>>()\n\
                 \x20   store.<<shared>>()\n\
                 \x20   selected = store\n\
                 \x20   if isinstance(selected, Local): selected.<<upload>>()\n\
                 \x20   else: selected.<<upload>>()\n",
            ),
        ],
        &[
            "provider.py/Local#upload().",
            "provider.py/store.",
            "?",
            "?",
            "provider.py/Provider#shared().",
            "provider.py/Local#upload().",
            "?",
        ],
    );
    check_each(&[(
        "def choose(flag):\n\
         \x20   if flag: x = A()\n\
         \x20   else: x = B()\n\
         \x20   return x\n\
         def sequential():\n\
         \x20   x = A(); x.<<run>>()\n\
         \x20   x = B(); x.<<run>>()\n\
         \x20   return x\n\
         choose(flag).<<run>>(); sequential().<<run>>()\n",
        "A#run(). | B#run(). | ? | B#run().",
    )]);
}

#[test]
fn scopes_follow_the_rules_of_the_language() {
    check(
        &[(
            "a.py",
            "size = 1\n\
             def outer():\n\
             \x20   size = 2\n\
             \x20   def inner():\n\
             \x20       nonlocal size\n\
             \x20       <<size>> = 3\n\
             \x20   def reads(): return <<size>>\n\
             \x20   def top():\n\
             \x20       global size\n\
             \x20       return <<size>>\n\
             class Shape:\n\
             \x20   size = <<size>>\n\
             \x20   def area(self): return <<size>>\n\
             \x20   other = <<size>>\n\
             [size for size in range(3)]\n\
             <<size>>\n\
             def print(x): ...\n\
             <<print>>(<<len>>('x'))\n",
        )],
        &[
            "local 3",
            "local 3",
            "a.py/size.",
            "a.py/size.",
            // Method bodies skip the class namespace.
            "a.py/size.",
            "a.py/Shape#size.",
            "a.py/size.",
            "a.py/print().",
            "-",
        ],
    );
}

#[test]
fn arguments_with_names_lead_to_parameters() {
    check(
        &[(
            "a.py",
            "from dataclasses import dataclass\n\
             from typing import NamedTuple\n\
             @dataclass\n\
             class Point:\n\
             \x20   x: int\n\
             \x20   y: int = 0\n\
             class Pair(NamedTuple):\n\
             \x20   one: Point\n\
             class Base:\n\
             \x20   def __init__(self, *, color=None): ...\n\
             class Derived(Base):\n\
             \x20   def __init__(self, width, **others): super().__init__(**others)\n\
             class Hides(Base):\n\
             \x20   def __init__(self, **others): use(others)\n\
             def f(a, /, b, *c, d, **e): ...\n\
             f(<<a>>=1, <<b>>=2, <<c>>=3, <<d>>=4, <<x>>=5)\n\
             Point(<<x>>=1, <<y>>=2)\n\
             Pair(<<one>>=Point(1)).<<one>>.<<x>>\n\
             Derived(<<width>>=1, <<color>>=2)\n\
             Hides(<<color>>=2)\n\
             print(<<sep>>='')\n",
        )],
        &[
            // The keyword goes to `**e`, not to positional-only `a`.
            "?",
            "a.py/f().(b)",
            "?",
            "a.py/f().(d)",
            "?",
            "a.py/Point#x.",
            "a.py/Point#y.",
            "a.py/Pair#one.",
            "a.py/Pair#one.",
            "a.py/Point#x.",
            "a.py/Derived#__init__().(width)",
            "a.py/Base#__init__().(color)",
            "?",
            "-",
        ],
    );
}

#[test]
fn functions_keep_their_name_and_type_below_decorators() {
    check(
        &[(
            "a.py",
            "import functools\n\
             from contextlib import contextmanager\n\
             class Thing:\n\
             \x20   def run(self): ...\n\
             def plain(function):\n\
             \x20   @functools.wraps(function)\n\
             \x20   def wrapper(*args, **kwargs): return function(*args, **kwargs)\n\
             \x20   return wrapper\n\
             @plain\n\
             def make(): return Thing()\n\
             @contextmanager\n\
             def opened(): yield Thing()\n\
             @functools.lru_cache(maxsize=None)\n\
             def cached(): return Thing()\n\
             class Lazy:\n\
             \x20   @functools.cached_property\n\
             \x20   def thing(self): return Thing()\n\
             \x20   def set(self, thing): ...\n\
             \x20   both = property(lambda self: Thing(), set)\n\
             async def later(): return Thing()\n\
             async def main():\n\
             \x20   <<make>>().<<run>>()\n\
             \x20   with opened() as thing: thing.<<run>>()\n\
             \x20   <<cached>>().<<run>>()\n\
             \x20   Lazy().<<thing>>.<<run>>()\n\
             \x20   Lazy().both.<<run>>()\n\
             \x20   (await later()).<<run>>()\n\
             \x20   later().<<run>>()\n",
        )],
        &[
            "a.py/make().",
            "a.py/Thing#run().",
            "a.py/Thing#run().",
            "a.py/cached().",
            "a.py/Thing#run().",
            "a.py/Lazy#thing().",
            "a.py/Thing#run().",
            "a.py/Thing#run().",
            "a.py/Thing#run().",
            "?",
        ],
    );
}

#[test]
fn what_the_code_does_not_tell_is_open() {
    check(
        &[(
            "a.py",
            "import outside\n\
             class Thing:\n\
             \x20   def run(self): ...\n\
             \x20   def strip(self): ...\n\
             class Mixed(outside.Base): ...\n\
             class Changes:\n\
             \x20   def __getattr__(self, name): ...\n\
             def f(thing, text: str, foreign: outside.Type):\n\
             \x20   thing.<<run>>(); thing.<<stroll>>()\n\
             \x20   text.<<run>>(); text.<<strip>>()\n\
             \x20   foreign.<<run>>(); outside.<<run>>()\n\
             \x20   Mixed().<<run>>()\n\
             \x20   Changes().<<run>>()\n\
             \x20   getattr(thing, 'x').<<run>>()\n\
             \x20   <<Thing>>().<<stroll>>()\n\
             \x20   <<run>>()\n",
        )],
        &[
            "?",
            "-",
            // `str` has no `run`; a project candidate prevents external classification.
            "?",
            "-",
            "-",
            "-",
            "?",
            "?",
            "?",
            "a.py/Thing#",
            "-",
            "?",
        ],
    );
}

#[test]
fn outside_is_only_what_is_sure_to_be_there() {
    check_each(&[
        // External generic types can carry project arguments.
        (
            "import outside\n\
             def f(a: outside.Mapped[A], b: outside.Mapped[int], c: outside.Mapped[list[A]]):\n\
             \x20   a.<<run>>(); b.<<run>>(); c.<<run>>()\n\
             \x20   a.inner.<<run>>(); b.inner.<<run>>()\n",
            "? | - | ? | ? | -",
        ),
        // Dynamic class factories can introduce project attributes.
        (
            "from enum import Enum\n\
             from typing import NamedTuple\n\
             C = type('C', (A,), {}); D = Enum('D', 'run'); E = NamedTuple('E', [('run', int)])\n\
             C.<<run>>; D.<<run>>; E(1).<<run>>; type(A()).<<run>>\n",
            "? | ? | ? | A#run().",
        ),
        // Broad built-in annotations permit project subclasses.
        (
            "def f(a: type, b: object, c: Exception):\n\
             \x20   a.<<run>>; b.<<run>>; c.<<run>>; a.<<__name__>>; c.<<args>>\n\
             class C: args = 1\n",
            "? | ? | ? | - | -",
        ),
        // Project code can patch external objects.
        (
            "import outside\n\
             outside.place.run = 1\n\
             outside.place.<<run>>; outside.<<walk>>; outside.place.run.<<walk>>\n\
             class C:\n\
             \x20   def walk(self): pass\n",
            "? | - | ?",
        ),
        (
            "import outside\n\
             class C:\n\
             \x20   one: outside.One\n\
             class D(C):\n\
             \x20   def __init__(self): self.one = A()\n\
             C().one.<<run>>; D().one.<<run>>\n",
            "- | A#run().",
        ),
        // Dynamic namespaces and mocks may expose project attributes.
        (
            "from argparse import Namespace\n\
             from types import ModuleType\n\
             from unittest.mock import Mock\n\
             def f(a: Namespace, b: ModuleType, c: Mock):\n\
             \x20   a.<<run>>; b.<<run>>; c.<<run>>; c.<<called>>\n\
             class C: called = 1\n",
            "? | ? | ? | -",
        ),
        (
            "import click\n\
             @click.pass_context\n\
             def f(context: click.Context): context.<<run>>; context.obj.<<run>>\n",
            "- | ?",
        ),
        // Reading an attribute before writing it requires a prior binding.
        (
            "class C:\n\
             \x20   def f(self): self.<<run>> = g(self.<<run>>)\n",
            "? | ?",
        ),
        // Dynamic `__getattr__` keeps unresolved alternatives open.
        (
            "class C: pass\n\
             class D:\n\
             \x20   def __getattr__(self, name): ...\n\
             def f(a, b):\n\
             \x20   one = A() if a else C(); one.<<run>>\n\
             \x20   two = A() if a else D(); two.<<run>>\n\
             \x20   three = C() if a else D(); three.<<run>>\n",
            "A#run(). | A#run(). | ?",
        ),
    ]);
    // Project-specific package and attribute prefixes weaken external classification.
    check(
        &[
            ("app/__init__.py", "def app_run(): pass\ndef run(): pass\n"),
            (
                "main.py",
                "from pytest_app import one\n\
                 from outside import other\n\
                 one.<<run>>; other.<<run>>; other.<<app_run>>\n",
            ),
            ("pyproject.toml", ""),
        ],
        &["?", "-", "?"],
    );
    // Namespace package directories have no definition symbol.
    check(
        &[
            ("app/parts/wheel.py", "class Wheel: pass\n"),
            (
                "main.py",
                "import <<app>>.<<parts>>.<<wheel>>\n\
                 from <<app>> import <<parts>>, <<other>>\n\
                 from <<app>>.<<parts>>.<<wheel>> import <<Wheel>>\n\
                 import other.<<parts>>\n",
            ),
        ],
        &[
            "?",
            "?",
            "app/parts/wheel.py/",
            "?",
            "?",
            "-",
            "?",
            "?",
            "app/parts/wheel.py/",
            "app/parts/wheel.py/Wheel#",
            "-",
        ],
    );
}

#[test]
fn arguments_with_names_are_passed_on() {
    check_each(&[
        (
            "from functools import partial, partialmethod\n\
             def f(size, **others): pass\n\
             g = partial(f, <<size>>=1, <<color>>=2)\n\
             g(<<size>>=2); partial(g, <<size>>=3)\n\
             class C:\n\
             \x20   color = 1\n\
             \x20   h = partialmethod(f, <<size>>=1)\n",
            "f().(size) | ? | ? | ? | f().(size)",
        ),
        (
            "from dataclasses import dataclass, replace\n\
             import copy\n\
             @dataclass\n\
             class Point:\n\
             \x20   x: int\n\
             def f(point: Point): replace(point, <<x>>=1); copy.replace(point, <<x>>=1)\n",
            "Point#x. | Point#x.",
        ),
        // An external wrapper may forward keywords to a project callback.
        (
            "import outside\n\
             def f(size): pass\n\
             outside.call(f, <<size>>=1); outside.call(1, <<size>>=1); print(<<size>>=1)\n\
             def g(a): outside.call(a, <<size>>=1); outside.call(cls=a, <<size>>=1)\n",
            "? | - | - | - | ?",
        ),
        // Project fixtures can read custom pytest marker arguments.
        (
            "import pytest\n\
             def f(size, reason): pass\n\
             @pytest.mark.slow(<<size>>=1)\n\
             @pytest.mark.skipif(True, <<reason>>='')\n\
             def test_f(): pass\n",
            "? | -",
        ),
        // `super()` follows the receiver's MRO, not the mixin's standalone MRO.
        (
            "class Plain:\n\
             \x20   def __init__(self, size): pass\n\
             class Mixin:\n\
             \x20   def __init__(self, **others): super().__init__(**others)\n\
             class Both(Mixin, Plain): pass\n\
             Both(<<size>>=1); Mixin(<<size>>=1)\n\
             class Unclear(Mixin, unknown, Plain): pass\n\
             Unclear(<<size>>=1)\n",
            "Plain#__init__().(size) | ? | ?",
        ),
        // An override may accept a keyword absent from the base signature.
        (
            "class Base:\n\
             \x20   def go(self): self.go(<<speed>>=1)\n\
             class Fast(Base):\n\
             \x20   def go(self, speed): pass\n\
             class Item:\n\
             \x20   title = 1\n\
             \x20   @classmethod\n\
             \x20   def create(cls, **values): return cls()\n\
             Item.create(<<title>>=1, <<other>>=2)\n",
            "? | ? | -",
        ),
        (
            "def f(a: type, size): a(<<size>>=1)\n\
             class C(list): pass\n\
             C(<<size>>=1)\n",
            "? | -",
        ),
        (
            "from typing import NamedTuple\n\
             class Point(NamedTuple):\n\
             \x20   x: int\n\
             Point(1)._replace(<<x>>=2)\n",
            "Point#x.",
        ),
        // Stored keywords can flow to later calls.
        (
            "from unittest.mock import Mock\n\
             def f(size, name): pass\n\
             class C(dict): pass\n\
             dict(<<size>>=1); C(<<size>>=1); {}.update(<<size>>=1); Mock(<<size>>=1, <<name>>='f')\n",
            "? | ? | ? | ? | -",
        ),
    ]);
}

#[test]
fn attributes_belong_to_the_class_that_declares_them() {
    check(
        &[(
            "a.py",
            "class Base:\n\
             \x20   kind: str\n\
             \x20   def __init__(self):\n\
             \x20       self.<<count>> = 0\n\
             \x20       self.shape = None\n\
             \x20   @property\n\
             \x20   def <<width>>(self): ...\n\
             \x20   @width.setter\n\
             \x20   def <<width>>(self, value): ...\n\
             class Derived(Base):\n\
             \x20   def __init__(self):\n\
             \x20       self.<<kind>> = 'x'\n\
             \x20       self.<<width>> = self.<<width>>\n\
             \x20       self.<<shape>> = 1\n\
             \x20       self.<<count>> += 1\n\
             \x20   def grow(self): self.<<count>> += 1; self.<<shape>>\n",
        )],
        &[
            "defined",
            "defined",
            "a.py/Base#width().",
            "a.py/Base#kind.",
            "a.py/Base#width().",
            "a.py/Base#width().",
            "defined",
            "a.py/Base#count.",
            "a.py/Base#count.",
            "a.py/Derived#shape.",
        ],
    );
}

#[test]
fn enums_patterns_and_type_parameters() {
    check(
        &[(
            "a.py",
            "from enum import Enum\n\
             class Color(Enum):\n\
             \x20   RED = 1\n\
             \x20   def mix(self): return self\n\
             class Dot:\n\
             \x20   __match_args__ = ('x',)\n\
             \x20   def __init__(self, x: Color): self.x = x\n\
             class Stack[T]:\n\
             \x20   def pop(self) -> <<T>>: ...\n\
             type Colors = list[<<Color>>]\n\
             def f(value, stack: Stack[Color], all: Colors):\n\
             \x20   Color.<<RED>>.<<mix>>()\n\
             \x20   stack.pop().<<mix>>()\n\
             \x20   all[0].<<mix>>()\n\
             \x20   for each in Color: each.<<mix>>()\n\
             \x20   match value:\n\
             \x20       case <<Color>>.<<RED>>: ...\n\
             \x20       case <<Dot>>(<<x>>=inner): value.<<x>>\n\
             \x20       case Color() as color: color.<<mix>>()\n",
        )],
        &[
            "a.py/Stack#[T]",
            "a.py/Color#",
            "a.py/Color#RED.",
            "a.py/Color#mix().",
            "a.py/Color#mix().",
            "a.py/Color#mix().",
            "a.py/Color#mix().",
            "a.py/Color#",
            "a.py/Color#RED.",
            "a.py/Dot#",
            "a.py/Dot#x.",
            "a.py/Dot#x.",
            "a.py/Color#mix().",
        ],
    );
}

#[test]
fn a_stub_completes_the_code_next_to_it() {
    check(
        &[
            (
                "fast.pyi",
                "class Engine:\n    def run(self) -> Result: ...\nclass Result:\n    def show(self): ...\n",
            ),
            ("slow.py", "def go(): ...\n"),
            ("slow.pyi", "def go() -> int: ...\ndef made_later(): ...\n"),
            (
                "main.py",
                "import fast, slow\nfast.<<Engine>>().<<run>>().<<show>>()\nslow.<<go>>()\nslow.<<made_later>>()\n",
            ),
        ],
        &[
            "fast.pyi/Engine#",
            "fast.pyi/Engine#run().",
            "fast.pyi/Result#show().",
            "slow.py/go().",
            "slow.pyi/made_later().",
        ],
    );
}

#[test]
fn private_names_belong_to_one_class() {
    check(
        &[(
            "a.py",
            "class A:\n\
             \x20   __size: int = 0\n\
             \x20   def f(self): return self.<<__size>>\n\
             \x20   def __run(self): ...\n\
             class B(A):\n\
             \x20   def __init__(self): self.<<__size>> = 1\n\
             \x20   def g(self): return self.<<__size>>\n\
             \x20   def h(self): self.<<__run>>()\n\
             B().<<_A__run>>()\n",
        )],
        &[
            "a.py/A#_A__size.",
            "defined",
            "a.py/B#_B__size.",
            "?",
            "a.py/A#_A__run().",
        ],
    );
}

#[test]
fn comprehensions_do_not_see_the_class_around_them() {
    check(
        &[(
            "a.py",
            "size = 1\n\
             all = [1]\n\
             class A:\n\
             \x20   size = 2\n\
             \x20   all = [2]\n\
             \x20   one = [<<size>> for y in <<all>>]\n\
             \x20   two = [z for y in all for z in <<all>>]\n",
        )],
        &["a.py/size.", "a.py/A#all.", "a.py/all."],
    );
}

#[test]
fn a_class_makes_what_its_new_returns() {
    check(
        &[(
            "a.py",
            "class A:\n\
             \x20   def __new__(cls): return B()\n\
             \x20   def run(self): ...\n\
             class B:\n\
             \x20   def __new__(cls, *others):\n\
             \x20       self = super().__new__(cls)\n\
             \x20       return self\n\
             \x20   def run(self): ...\n\
             A().<<run>>(); B().<<run>>()\n",
        )],
        &["a.py/B#run().", "a.py/B#run()."],
    );
}

#[test]
fn loops_end_with_what_their_exits_leave() {
    check(
        &[
            (
                "a.py",
                "class A:\n\
                 \x20   def run(self): ...\n\
                 class B:\n\
                 \x20   def run(self): ...\n\
                 def first(stop):\n\
                 \x20   while True:\n\
                 \x20       x = A()\n\
                 \x20       if stop: break\n\
                 \x20       x = B()\n\
                 \x20   x.<<run>>()\n\
                 \x20   return x\n\
                 def second(all):\n\
                 \x20   for x in all:\n\
                 \x20       x = A()\n\
                 \x20       break\n\
                 \x20   else:\n\
                 \x20       x = B()\n\
                 \x20   return x\n",
            ),
            (
                "b.py",
                "from a import first, second\nfirst(1).<<run>>()\nsecond([]).<<run>>()\n",
            ),
        ],
        &[
            "a.py/A#run().",
            "a.py/A#run().",
            "a.py/A#run(). a.py/B#run().",
        ],
    );
}

#[test]
fn a_base_that_is_not_known_hides_the_bases_after_it() {
    check(
        &[(
            "a.py",
            "from outside import Other\n\
             class A:\n\
             \x20   def __init__(self): self.size = 1\n\
             \x20   def run(self): ...\n\
             class B(Other, A): ...\n\
             class C(A, Other): ...\n\
             class D(C, B): ...\n\
             B().<<run>>(); C().<<run>>(); D().<<run>>()\n\
             B().<<size>>\n",
        )],
        // Instance attributes take precedence over ordinary class attributes.
        &["?", "a.py/A#run().", "?", "a.py/A#size."],
    );
}

#[test]
fn overloads_link_to_the_implementation_or_the_first_signature() {
    check(
        &[
            (
                "base.py",
                "from typing import overload\n\
                 @overload\ndef <<make>>(x: int) -> int: ...\n\
                 @overload\ndef <<make>>(x: str) -> str: ...\n\
                 def <<make>>(x): return x\n",
            ),
            (
                "other.pyi",
                "from typing import overload\n\
                 @overload\ndef <<pick>>(x: int) -> int: ...\n\
                 @overload\ndef <<pick>>(x: str) -> str: ...\n",
            ),
            (
                "factory.py",
                "from base import <<make>>\nfrom other import pick\n<<make>>(1); <<pick>>('')\n",
            ),
        ],
        &[
            "base.py/make().",
            "base.py/make().",
            "defined",
            "defined",
            "other.pyi/pick().",
            "base.py/make().",
            "base.py/make().",
            "other.pyi/pick().",
        ],
    );
}

#[test]
fn the_first_overload_that_fits_counts() {
    check(
        &[(
            "a.py",
            "from typing import Literal, overload\n\
             class A:\n\
             \x20   def run(self): ...\n\
             class B:\n\
             \x20   def run(self): ...\n\
             @overload\n\
             def f(x: int) -> A: ...\n\
             @overload\n\
             def f(x: str, y: int = 1) -> B: ...\n\
             @overload\n\
             def f(x: None) -> A: ...\n\
             @overload\n\
             def f(x: object) -> B: ...\n\
             def f(*all): ...\n\
             f(1).<<run>>(); f('').<<run>>(); f(None).<<run>>(); f(A()).<<run>>()\n\
             @overload\n\
             def g(x: Literal[True]) -> A: ...\n\
             @overload\n\
             def g(x: Literal[False]) -> B: ...\n\
             def g(x): ...\n\
             g(False).<<run>>()\n",
        )],
        &[
            "a.py/A#run(). a.py/B#run().",
            "a.py/B#run().",
            "a.py/A#run().",
            "a.py/B#run().",
            // Types alone cannot select a literal value.
            "a.py/A#run(). a.py/B#run().",
        ],
    );
}

#[test]
fn tuples_are_taken_apart_by_their_length() {
    check(
        &[(
            "a.py",
            "class A:\n\
             \x20   def run(self): ...\n\
             class B:\n\
             \x20   def run(self): ...\n\
             for a, b in zip([A()], [B()]): a.<<run>>(); b.<<run>>()\n\
             c, (d, *e) = A(), (B(), A(), A())\n\
             c.<<run>>(); d.<<run>>(); e[0].<<run>>()\n",
        )],
        &[
            "a.py/A#run().",
            "a.py/B#run().",
            "a.py/A#run().",
            "a.py/B#run().",
            "a.py/A#run().",
        ],
    );
}

#[test]
fn other_files_see_what_a_module_holds_at_its_end() {
    check(
        &[
            (
                "one.py",
                "def run(): pass\ndef stop(): pass\nclass Task: pass\n",
            ),
            ("two.py", "def run(): pass\ndef stop(): pass\n"),
            (
                "app.py",
                "from one import run, stop, <<Task>>\n\
                 def later(): <<run>>()\n\
                 <<run>>()\n\
                 class Early:\n\
                 \x20   first = <<run>>\n\
                 class Field:\n\
                 \x20   <<run>> = <<run>>\n\
                 def run(): pass\n\
                 <<run>>()\n\
                 class Late(run=<<run>>): pass\n\
                 if later: from two import stop\n\
                 class Task(<<Task>>): pass\n\
                 def with_default(task=<<Task>>): pass\n",
            ),
            ("main.py", "from app import <<run>>, <<stop>>, <<Task>>\n"),
        ],
        &[
            "one.py/Task#",
            "app.py/run().",
            "one.py/run().",
            "one.py/run().",
            "defined",
            "one.py/run().",
            "app.py/run().",
            "app.py/run().",
            "one.py/Task#",
            "app.py/Task#",
            "app.py/run().",
            "one.py/stop(). two.py/stop().",
            "app.py/Task#",
        ],
    );
}

#[test]
fn strings_in_all_are_names_of_the_module() {
    check(
        &[
            ("one.py", "def a(): pass\ndef b(): pass\n"),
            (
                "pkg/__init__.py",
                "__all__ = ['<<a>>', '<<late>>', '<<gone>>', '<<sub>>', '<<print>>', 'not a name']\n\
                 from one import *\n\
                 def late(): pass\n\
                 def gone(): pass\n\
                 def late(): pass\n\
                 del gone\n\
                 __all__ += ('<<b>>',)\n\
                 __all__.extend(['<<Task>>'])\n\
                 class Task: pass\n\
                 def inside():\n\
                 \x20   __all__ = ['<<a>>']\n",
            ),
            ("pkg/sub.py", "def gone(): pass\n"),
        ],
        &[
            "one.py/a().",
            "pkg/__init__.py/late(+1).",
            "?",
            "?",
            "-",
            "one.py/b().",
            "pkg/__init__.py/Task#",
            "-",
        ],
    );
}

#[test]
fn a_star_replaces_what_was_there_before() {
    check(
        &[
            ("one.py", "def a(): pass\ndef b(): pass\ndef c(): pass\n"),
            ("two.py", "def a(): pass\ndef b(): pass\n"),
            (
                "after.py",
                "def a(): pass\ndef d(): pass\n<<a>>()\nfrom one import *\n<<a>>(); <<b>>(); <<d>>()\n",
            ),
            (
                "either.py",
                "from one import *\ntry:\n    from two import *\nexcept ImportError:\n    pass\n<<a>>(); <<c>>()\n",
            ),
            ("last.py", "from one import *\nfrom two import *\n"),
            ("pkg/__init__.py", ""),
            (
                "pkg/lost.py",
                "def a(): pass\ndef _a(): pass\nfrom .gone import *\n<<a>>(); <<_a>>()\n",
            ),
            (
                "main.py",
                "import after, either, last\nafter.<<a>>; either.<<a>>; last.<<a>>; last.<<c>>\n",
            ),
        ],
        &[
            "after.py/a().",
            "one.py/a().",
            "one.py/b().",
            "after.py/d().",
            "one.py/a(). two.py/a().",
            "one.py/c().",
            // The missing module may export the same name.
            "?",
            "pkg/lost.py/_a().",
            // Unconditional imports shadow earlier bindings; conditional ones retain both.
            "one.py/a().",
            "one.py/a(). two.py/a().",
            "two.py/a().",
            "one.py/c().",
        ],
    );
}

#[test]
fn where_several_things_fit_no_first_one_wins() {
    let many = (0..9).map(|number| format!("    if a: from m{number} import many\n"));
    let many = format!("def f(a):\n{}    <<many>>()\n", many.collect::<String>());
    let modules = (0..9).map(|number| (format!("m{number}.py"), "def many(): pass\n"));
    let modules = modules.collect::<Vec<_>>();
    let mut files = vec![
        ("one.py", "class Base:\n    def run(self): pass\n"),
        ("two.py", "class Base:\n    def run(self): pass\n"),
        (
            "app.py",
            "import sys\n\
             if sys.argv: from one import Base\n\
             else: from two import Base\n\
             class Own(<<Base>>):\n\
             \x20   def stop(self): pass\n\
             Own().<<run>>(); Own().<<stop>>()\n",
        ),
        ("many.py", &many),
        // Import roots have no known relative precedence.
        ("tools.py", "def cut(): pass\n"),
        ("src/tools.py", "def cut(): pass\n"),
        ("src/alone.py", "def cut(): pass\n"),
        (
            "tests/test_tools.py",
            "from <<tools>> import <<cut>>\nfrom <<alone>> import <<cut>>\n",
        ),
        (
            "calls.py",
            "from typing import Callable, overload\n\
             class A: x = 1\n\
             class B: x = 1\n\
             def one(f: Callable[[A], None]): pass\n\
             def two(f: Callable[[B], None]): pass\n\
             def g(a):\n\
             \x20   call = one if a else two\n\
             \x20   call(lambda v: v.<<x>>)\n\
             class M1(type): y = 1\n\
             class M2(type): y = 1\n\
             class C1(metaclass=M1): pass\n\
             class C2(metaclass=M2): pass\n\
             class C3(C1, C2): pass\n\
             C1.<<y>>; C3.<<y>>\n",
        ),
    ];
    files.extend(modules.iter().map(|(path, text)| (path.as_str(), *text)));
    check(
        &files,
        &[
            "one.py/Base# two.py/Base#",
            "?",
            "app.py/Own#stop().",
            "?",
            "?",
            "?",
            "src/alone.py/",
            "src/alone.py/cut().",
            "calls.py/A#x. calls.py/B#x.",
            "calls.py/M1#y.",
            "?",
        ],
    );
}

#[test]
fn code_elsewhere_can_replace_what_is_known() {
    check_each(&[
        // Include transitive method writes, but not writes to unrelated attributes.
        (
            "class P:\n\
             \x20   def swap(self): self.x = B()\n\
             \x20   def twice(self): self.swap()\n\
             \x20   def other(self): self.y = B()\n\
             \x20   def go(self):\n\
             \x20       self.x = A(); self.x.<<run>>(); self.other(); self.x.<<run>>(); self.twice(); self.x.<<run>>()\n",
            "A#run(). | A#run(). | A#run(). B#run().",
        ),
        // An unknown call can mutate an object passed to it.
        (
            "class P:\n\
             \x20   def go(self, call):\n\
             \x20       self.x = A(); call(1); self.x.<<run>>(); call(self); self.x.<<run>>()\n\
             \x20   def set(self): self.x = B()\n",
            "A#run(). | A#run(). B#run().",
        ),
        // Parameters can alias; deletion exposes the class attribute.
        (
            "class P:\n\
             \x20   x = A()\n\
             \x20   def __init__(self): self.x = B()\n\
             def f(one: P, two: P):\n\
             \x20   one.x = A(); two.x = B(); one.x.<<run>>()\n\
             \x20   one.x = B(); one.x.<<run>>(); del one.x; one.x.<<run>>()\n",
            "? | B#run(). | ?",
        ),
        // A function with `global` can rebind the module variable.
        (
            "x = A()\n\
             x.<<run>>()\n\
             def swap():\n\
             \x20   global x\n\
             \x20   x = B()\n\
             swap(); x.<<run>>()\n",
            "A#run(). B#run(). | A#run(). B#run().",
        ),
        // External writes invalidate inferred but not annotated attributes.
        (
            "class P:\n\
             \x20   def __init__(self): self.x = A(); self.y: A = A()\n\
             \x20   def go(self): self.x.<<run>>(); self.y.<<run>>()\n\
             def patch(p): p.x = B(); p.y = B()\n",
            "? | A#run().",
        ),
        // A property setter need not store the assigned value.
        (
            "class P:\n\
             \x20   @property\n\
             \x20   def x(self): return A()\n\
             \x20   @x.setter\n\
             \x20   def x(self, value): pass\n\
             p = P(); p.x = B(); p.x.<<run>>()\n",
            "A#run().",
        ),
        // Mutation invalidates the inferred list element type.
        (
            "xs = [A()]\n\
             xs[0].<<run>>()\n\
             ys = [A()]\n\
             ys.append(B())\n\
             for y in ys: y.<<run>>()\n",
            "A#run(). | ?",
        ),
    ]);
}

#[test]
fn any_line_can_be_the_last_one_that_runs() {
    check_each(&[
        // Exceptional paths enter `finally` but do not continue past it.
        (
            "def f():\n\
             \x20   x = A()\n\
             \x20   try: x = B()\n\
             \x20   finally: x.<<run>>()\n\
             \x20   x.<<run>>()\n",
            "A#run(). B#run(). | B#run().",
        ),
        // A context manager can suppress an exception.
        (
            "x = A()\n\
             with lock: x = B()\n\
             x.<<run>>()\n",
            "A#run(). B#run().",
        ),
        // Propagation through this chain exceeds the loop iteration limit.
        (
            "a = b = c = d = e = A()\n\
             for i in range(9):\n\
             \x20   a.<<run>>()\n\
             \x20   a = b; b = c; c = d; d = e; e = B()\n\
             a.<<run>>()\n",
            "? | ?",
        ),
        // Defaults execute at definition time; chained comparisons short-circuit.
        (
            "x = A()\n\
             f = lambda a=(x := B()): a\n\
             x.<<run>>()\n\
             y = A()\n\
             1 > 2 > (y := B())\n\
             y.<<run>>()\n",
            "B#run(). | A#run(). B#run().",
        ),
        // Handler exit removes the exception binding.
        (
            "error = A()\n\
             class C:\n\
             \x20   try: pass\n\
             \x20   except ValueError as error: pass\n\
             \x20   error.<<run>>()\n",
            "A#run().",
        ),
    ]);
}

#[test]
fn unrelated_methods_do_not_exhaust_a_pipeline_with_a_missing_base() {
    // Repeated misses on `forward` must not spend the pipeline's budget
    // scanning unrelated classes with the same method name.
    let models = (0..320)
        .map(|i| format!("class Model{i}:\n    def forward(self): ...\n"))
        .collect::<String>();
    let pipeline = format!(
        "class Base:\n    def forward(self): ...\n\
         class Pipeline(Missing, Base):\n\
         \x20   def <<_preprocess_chat>>(self, inputs): return inputs\n\
         \x20   def <<preprocess>>(self, inputs): return self.<<_preprocess_chat>>(inputs)\n\
         \x20   def _preprocess_batch(self, group):\n\
         \x20       self.<<preprocess>>(group[0])\n\
         \x20       return self.<<_preprocess_chat>>(group)\n\
         \x20   def _forward_batches(self): return [self.<<forward>>, {}]\n",
        "self.forward, ".repeat(256),
    );
    check(
        &[("models.py", &models), ("pipeline.py", &pipeline)],
        &[
            "defined",
            "defined",
            "pipeline.py/Pipeline#_preprocess_chat().",
            "pipeline.py/Pipeline#preprocess().",
            "pipeline.py/Pipeline#_preprocess_chat().",
            "?",
        ],
    );
}

#[test]
fn classes_below_have_a_say_in_what_self_has() {
    check_each(&[
        (
            "class P:\n\
             \x20   part = A()\n\
             \x20   def make(self): return A()\n\
             \x20   @staticmethod\n\
             \x20   def plain(): return A()\n\
             \x20   def go(self):\n\
             \x20       self.<<make>>().<<run>>(); self.part.<<run>>(); self.plain().<<run>>()\n\
             P().make().<<run>>()\n\
             class Q(P):\n\
             \x20   part = B()\n\
             \x20   def make(self): super().make().<<run>>(); return B()\n\
             \x20   def plain(self): return B()\n",
            "P#make(). | A#run(). B#run(). | A#run(). B#run(). | A#run(). B#run(). | A#run(). | A#run().",
        ),
        // Base initializers can shadow plain class attributes on instances.
        (
            "class Base:\n\
             \x20   def __init__(self): self.x = A()\n\
             class Q(Base):\n\
             \x20   x = B()\n\
             class R(Base):\n\
             \x20   x: B\n\
             class S:\n\
             \x20   @property\n\
             \x20   def x(self): return B()\n\
             class T(S, Base): pass\n\
             Q.x.<<run>>(); Q().x.<<run>>(); R().x.<<run>>(); T().x.<<run>>()\n",
            "B#run(). | A#run(). B#run(). | B#run(). | B#run().",
        ),
        // Conditional class bindings can fall back to the metaclass.
        (
            "class M(type):\n\
             \x20   def one(cls): return A()\n\
             \x20   def two(cls): return A()\n\
             class P(metaclass=M):\n\
             \x20   if name:\n\
             \x20       def one(self): return B()\n\
             \x20   def two(self): return B()\n\
             P.<<one>>; P.<<two>>; P().<<one>>\n",
            "M#one(). P#one(). | P#two(). | P#one().",
        ),
        // A read-modify-write cannot establish the initial definition.
        (
            "class One:\n\
             \x20   def go(self):\n\
             \x20       self.x = [*self.<<x>>, 1]\n\
             \x20       self.y = [*self.<<y>>, 1]\n\
             \x20       self.y = []\n\
             class Two:\n\
             \x20   x = []\n\
             class Both(One, Two):\n\
             \x20   def go(self): self.<<x>>\n",
            "? | One#y. | Two#x.",
        ),
    ]);
}

#[test]
fn methods_with_a_meaning_of_their_own_are_asked_first() {
    check_each(&[
        (
            "class C:\n\
             \x20   def __iadd__(self, other): return A()\n\
             \x20   def __add__(self, other): return B()\n\
             class D(C):\n\
             \x20   def __radd__(self, other): return A()\n\
             c = C(); (c + 1).<<run>>(); (c + D()).<<run>>(); c += 1; c.<<run>>()\n",
            "B#run(). | ? | A#run().",
        ),
        (
            "class M(type):\n\
             \x20   def __call__(cls): return A()\n\
             class C(metaclass=M):\n\
             \x20   def run(self): pass\n\
             C().<<run>>()\n",
            "?",
        ),
        (
            "def replaced(function):\n\
             \x20   def inner(): return B()\n\
             \x20   return inner\n\
             def set_property(function): return B()\n\
             def first(cls): return A\n\
             @replaced\n\
             def make(): return A()\n\
             class P:\n\
             \x20   @set_property\n\
             \x20   def x(self): return A()\n\
             @first\n\
             class C:\n\
             \x20   def run(self): pass\n\
             make().<<run>>(); P().x.<<run>>(); C().<<run>>()\n",
            "B#run(). | B#run(). | A#run().",
        ),
        // `staticmethod` must not bind the receiver.
        (
            "def same(value): return value\n\
             class P:\n\
             \x20   plain = staticmethod(same)\n\
             P().plain(A()).<<run>>()\n",
            "A#run().",
        ),
    ]);
}

#[test]
fn headers_and_classes_see_names_in_their_own_way() {
    check_each(&[
        // Defaults use the enclosing scope; annotations see type parameters.
        (
            "T = name = A()\n\
             def f[T](a=T.<<run>>(), b=lambda: name.<<run>>(), c: <<T>> = 1):\n\
             \x20   name = B()\n\
             \x20   global T\n\
             \x20   T.<<run>>()\n",
            "A#run(). | A#run(). | f().[T] | A#run().",
        ),
        // Unbound class locals fall back to the module, not the enclosing function.
        (
            "x = A(); y = A()\n\
             def f(x, y):\n\
             \x20   class C:\n\
             \x20       <<x>>; <<y>>\n\
             \x20       def x(self, y=<<x>>, z=lambda a=<<y>>: a): pass\n\
             \x20       del y\n",
            "x. | y. | x. | y.",
        ),
        // Deleting a class binding restores module fallback.
        (
            "x = A()\n\
             class C:\n\
             \x20   for x in [B()]: x.<<run>>()\n\
             \x20   del x\n\
             \x20   def one(self, a=<<x>>): pass\n\
             \x20   def x(self): pass\n",
            "B#run(). | x.",
        ),
        (
            "x = A()\n\
             class C:\n\
             \x20   if name: x = B()\n\
             \x20   def one(self, a=<<x>>): pass\n",
            "C#x. x.",
        ),
        // Comprehensions skip class locals but retain type parameters.
        (
            "T = x = A()\n\
             def f():\n\
             \x20   x = B()\n\
             \x20   class C[T]:\n\
             \x20       global x\n\
             \x20       T = B()\n\
             \x20       [(x.<<run>>(), <<T>>) for one in [1]]\n",
            "B#run(). | f().C#[T]",
        ),
        // Exception targets are cleared at handler exit.
        (
            "def e(): pass\n\
             try: pass\n\
             except A as e:\n\
             \x20   def f(a=<<e>>): <<e>>.<<run>>()\n\
             except E as e:\n\
             \x20   e = B()\n\
             \x20   lambda: <<e>>.<<run>>()\n\
             def f():\n\
             \x20   try: pass\n\
             \x20   except A as e:\n\
             \x20       one = lambda: e.<<run>>()\n\
             \x20       e = B()\n\
             \x20       one()\n",
            "e. | e. | A#run(). | e. | B#run(). | A#run(). B#run().",
        ),
        // Nested functions inherit function-level `global`, not class-level `global`.
        (
            "x = A()\n\
             def f():\n\
             \x20   x = B()\n\
             \x20   def g():\n\
             \x20       global x\n\
             \x20       def h(): x.<<run>>()\n\
             \x20   class C:\n\
             \x20       global x\n\
             \x20       def h(self, a=x.<<run>>()): x.<<run>>()\n",
            "A#run(). | A#run(). | B#run().",
        ),
        // Rebinding a parameter affects subsequent references only.
        (
            "def f(value):\n\
             \x20   <<value>>\n\
             \x20   def value(): pass\n\
             \x20   <<value>>\n",
            "f().(value) | f().value().",
        ),
        // NFKC normalization makes the ligature equivalent to `fi`.
        (
            "def fi(): pass\n\
             def g():\n\
             \x20   def \u{fb01}(): pass\n\
             \x20   <<fi>>()\n",
            "g().fi().",
        ),
    ]);
}

#[test]
fn a_module_can_have_something_else_under_a_name() {
    check(
        &[
            (
                "lists.py",
                "def f(): pass\ndef g(): pass\n__all__ = ['f', 'g']\n__all__.remove('f')\n",
            ),
            (
                "pairs.py",
                "import lists\n__all__ = 'f', 'g'\ndef f(): pass\ndef g(): pass\n",
            ),
            (
                "some.py",
                "import os\nif os.name:\n    def f(): pass\ndef h(): pass\ndel h\n",
            ),
            (
                "stars.py",
                "def f(): pass\ndef g(): pass\ndef h(): pass\n\
                 from lists import *\n<<f>>(); <<g>>()\n\
                 from pairs import *\n<<f>>(); <<lists>>\n\
                 from some import *\n<<f>>(); <<h>>()\n",
            ),
            (
                "ways.py",
                "from lists import g\nif g: from some import f as g\n<<g>>()\n\
                 class C:\n    if g:\n        def g(): pass\n    <<g>>()\n",
            ),
            ("pkg/__init__.py", "def run(): pass\ndef go(): pass\n"),
            ("pkg/run.py", ""),
            ("user.py", "import pkg.run\npkg.<<run>>; pkg.<<go>>\n"),
            ("util.py", ""),
            ("tests/__init__.py", ""),
            ("tests/util.py", ""),
            ("tests/test_util.py", "import <<util>>\n"),
            (
                "patched.py",
                "def f(): pass\ndef g(): pass\ndef use(): <<f>>(); <<g>>()\n",
            ),
            (
                "patcher.py",
                "import patched\npatched.f = print\npatched.<<f>>(); patched.<<g>>()\n",
            ),
        ],
        &[
            // Either export may be removed.
            "?",
            "?",
            "pairs.py/f().",
            "?",
            "?",
            "stars.py/h().",
            "lists.py/g(). some.py/f().",
            "lists.py/g(). some.py/f(). ways.py/C#g().",
            // Importing `pkg.run` can replace the function of the same name.
            "?",
            "pkg/__init__.py/go().",
            // Test runner path configuration determines which `util` is visible.
            "?",
            "?",
            "patched.py/g().",
            "?",
            "patched.py/g().",
        ],
    );
}

#[test]
fn a_restored_test_patch_does_not_replace_a_module_function() {
    let service = "async def save(): pass\n\
                   async def safely():\n    await <<save>>()\n";
    let test = "from service import <<save>>, safely\n\
                async def test_save(): await <<save>>()\n\
                async def test_failure():\n\
                \x20   import service as mod\n\
                \x20   async def fail(): raise ValueError\n\
                \x20   saved = mod.save\n\
                \x20   mod.save = fail\n\
                \x20   try:\n        await safely()\n\
                \x20   finally:\n        mod.save = saved\n";
    check(
        &[("service.py", service), ("tests/unit/test_save.py", test)],
        &["service.py/save()."; 3],
    );
    // Neither a test path alone nor an unproven restore makes a write safe.
    for (path, writer) in [
        ("worker.py", test.to_owned()),
        ("test_save.py", test.replace("test_failure", "install")),
        ("test_save.py", test.replace("= saved", "= fail")),
        (
            "test_save.py",
            test.replace("await safely()", "saved = fail"),
        ),
    ] {
        check(&[("service.py", service), (path, &writer)], &["?"; 3]);
    }
    // A call through the temporarily changed module must not link to the original.
    let active = test.replace("await safely()", "await mod.<<save>>()");
    check(
        &[("service.py", service), ("test_save.py", &active)],
        &["?"; 4],
    );
}

/// Truncation must not preserve a seemingly unique partial answer.
#[test]
fn names_behind_a_limit_are_open() {
    let lines = |line: fn(usize) -> String| (0..120).map(line).collect::<String>();
    let text = format!(
        "class A:\n    def m(self): pass\n\
         class B:\n    def m(self): pass\n\
         class Box:\n    def __init__(self):\n        self.own = A()\n{}\
         def f(box: Box):\n    box.own.<<m>>()\n{}    box.v1.<<m>>(); box.v119.<<m>>()\n\
         class Deep:\n    def __init__(self):\n        self.up: Deep = self\n        self.a: A | B = A()\n\
         def g(deep: Deep):\n    deep.up.up.up.a.<<m>>()\n    deep.up.up.up.a = B()\n\
         \x20   deep.up.up.up.a.<<m>>()\n    deep.a.<<m>>()\n\
         def h(a: A | B):\n    if isinstance(a, B):\n        a.<<m>>()\n",
        lines(|number| format!("        self.v{number} = A()\n")),
        lines(|number| format!("    box.v{number} = B()\n")),
    );
    check(
        &[("a.py", &text)],
        &[
            "a.py/A#m().",
            "a.py/B#m().",
            "?",
            "a.py/A#m(). a.py/B#m().",
            "?",
            "a.py/A#m(). a.py/B#m().",
            "a.py/B#m().",
        ],
    );
    let parts = " and isinstance(a, B)".repeat(100);
    let condition = format!(
        "class A:\n    def m(self): pass\nclass B:\n    def m(self): pass\n\
         def f(a: A | B):\n    if isinstance(a, B){parts}:\n        a.<<m>>()\n"
    );
    check(&[("a.py", &condition)], &["?"]);
    let names = (0..100).map(|number| format!("p{number}: T, "));
    let call = format!(
        "from typing import TypeVar\nT = TypeVar('T')\n\
         class A:\n    def m(self): pass\nclass B:\n    def m(self): pass\n\
         def f({}) -> T: ...\nf({}B()).<<m>>()\nf(A()).<<m>>()\n",
        names.collect::<String>(),
        "A(), ".repeat(99),
    );
    check(&[("a.py", &call)], &["?", "?"]);
}

#[test]
fn recursion_does_not_keep_what_seemed_right_at_first() {
    let kinds = "from typing import overload\n\
                 class Base:\n    size = 1\n\
                 class Real(Base):\n    size = 2\n\
                 def make(): return Real()\n\
                 @overload\ndef pick(x: int) -> Base: ...\n\
                 @overload\ndef pick(x: Real) -> Real: ...\n\
                 def pick(x): return x\n\
                 class Far:\n    def go(self): return Real()\n";
    let files = [
        // All paths eventually recurse through `main` after several inference rounds.
        (
            "pkg/__init__.py",
            "from .far import thing, make, Far\nimport main\nend = main.name(1), main.test(1), main.call(1)\n",
        ),
        ("pkg/far.py", "from .further import thing, make, Far\n"),
        (
            "pkg/further.py",
            "from kinds import make, Far\nthing = make()\n",
        ),
        ("pkg/thing.py", "size = 3\n"),
        ("kinds.py", kinds),
        (
            "main.py",
            "import pkg\nfrom kinds import Base, pick\n\
             def name(n): return name(n - 1) if n else pkg.thing\n\
             def test(n):\n    if n: return test(n - 1)\n    x = pkg.make()\n    if isinstance(x, Base): return x\n\
             def call(n): return call(n - 1) if n else pick(pkg.make())\n\
             class Near:\n    def go(self): return self\n\
             class Both(pkg.Far, Near): pass\n\
             def base(n): return base(n - 1) if n else Both().go()\n\
             name(1).<<size>>\ntest(1).<<size>>\ncall(1).<<size>>\nbase(1).<<size>>\n",
        ),
    ];
    check(&files, &["kinds.py/Real#size."; 4]);
}
