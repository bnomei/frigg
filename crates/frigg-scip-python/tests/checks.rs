//! The tests that every builder needs, see [`frigg_scip::check`].

use frigg_scip::check::{self, Texts};
use frigg_scip_python::Python;

/// Files with the variants of their parts. There is something here for everything that one file can
/// learn from another.
const PARTS: &[(&str, &[&[&str]])] = &[
    ("pyproject.toml", &[&["[project]\n"]]),
    ("lib/pyproject.toml", &[&["[project]\n"]]),
    (
        "lib/src/pkg/__init__.py",
        &[&[
            "from .base import *\nfrom . import tools\n",
            "from .base import Base, make as build\n__all__ = ['Base', 'build']\n",
            "from .tools import Base\n__version__ = '1'\n",
            "",
        ]],
    ),
    (
        "lib/src/pkg/base.py",
        &[
            &[
                "from .tools import Mixin, wraps_it\n",
                "from pkg.tools import *\n",
                "from outside import Mixin, wraps_it\n",
            ],
            &[
                "__all__ = ['Base', 'make', 'Kind']\n",
                "__all__ = ['Base']\n__all__ += ['make']\n",
                "__all__ = ['Base', 'make']\n__all__.remove('make')\n",
                "import enum\n",
            ],
            &[
                "class Base(Mixin):\n",
                "class Base:\n",
                "class Base(Mixin, metaclass=Meta):\n",
                "class Base(Derived):\n",
            ],
            &[
                "    size: int = 0\n    def __init__(self, width=1, *, height=None): self.part = Part()\n",
                "    size = 0\n    def __init__(self, width, **others): super().__init__(**others)\n",
                "    @property\n    def size(self): return self.part\n    def __init__(self): self.part: Part = other()\n",
                "    size = property(lambda self: Part())\n    def __init__(self): self.part = self.other = None\n",
            ],
            &[
                "    def run(self): return self\n",
                "    def run(self): return Part()\n",
                "    @classmethod\n    def run(cls): return cls()\n",
                "    run = Part()\n",
                "    async def run(self): yield Part()\n",
                "    def run(self): self.part = self; return self.part\n",
            ],
            &[
                "    def __getattr__(self, name): ...\n",
                "    def __call__(self): return Part()\n",
                "    def __iter__(self): return iter([Part()])\n",
                "    def go(self): self.part = Part(); self.run(); self.part.turn(); return self.run().part\n",
            ],
            &[
                "class Part:\n    def turn(self): return self\n",
                "class Part(Mixin):\n    turn = 1\n",
                "from .tools import Part\n",
                "class Part[T]:\n    def turn(self) -> T: ...\n",
                "class Part:\n    def __new__(cls): return Base()\n    def turn(self): return self.__kept\n    __kept = 1\n",
            ],
            &[
                "def make(value): return value\n",
                "def make() -> 'Base': ...\n",
                "@wraps_it\ndef make(*, value: Base): return Base()\n",
                "make = lambda value: Base()\n",
                "make = Base\n",
                "@overload\ndef make(value: Kind) -> 'Part': ...\n@overload\ndef make(value: int = 1) -> 'Base': ...\ndef make(*all): ...\n",
                "def make(value):\n    while True:\n        out = Part()\n        if value: break\n        out = Base()\n    return out\n",
            ],
            &[
                "class Kind(enum.Enum):\n    ONE = 1\n",
                "class Kind:\n    ONE = Base()\n",
                "ONE = 1\ndef reset():\n    global ONE\n    ONE = Base()\n",
            ],
            &[
                "class Base(Base):\n    kept = make\ndef make(): return Part()\n",
                "from .tools import *\n",
                "try: from .tools import *\nexcept ImportError: from .gone import *\n",
                "if Kind: from .tools import Mixin as Base\nelse: from outside import Base\n",
            ],
        ],
    ),
    (
        "lib/src/pkg/tools.py",
        &[
            &[
                "from .base import Base\n",
                "import pkg.base\nfrom pkg import base as other\n",
                "from typing import TypeVar, Generic\nT = TypeVar('T')\n",
            ],
            &[
                "class Mixin:\n    def mixed(self): return self.part\n",
                "class Mixin(Base):\n    size = 1\n",
                "Mixin = object\n",
                "class Mixin(Generic[T]):\n    def __init__(self, value: T): self.value = value\n",
            ],
            &[
                "class Part:\n    def turn(self): ...\n",
                "class Meta(type):\n    def turn(cls): return cls()\n",
                "class Derived(Base):\n    def run(self): return super().run()\n",
            ],
            &[
                "def wraps_it(function): return function\n",
                "def wraps_it(function):\n    def wrapper(*a, **k): return function(*a, **k)\n    return wrapper\n",
                "def wraps_it(function: object) -> Base: ...\n",
            ],
            &[
                "def _hidden(): ...\n",
                "def value(turn): ...\n",
                "def mixed(): ...\n",
                "del Mixin\n",
            ],
            &[
                "def change(one): one.part = Base(); one.pkg_part = 1\n",
                "def change(one): return one\n",
                "def change(one): change_more(one)\ndef change_more(one): del one.part\n",
                "def change(one): pkg.base.Part = pkg.base.make = Base\n",
            ],
        ],
    ),
    (
        "lib/src/pkg/tools.pyi",
        &[&[
            "def wraps_it(function): ...\ndef added(): ...\n",
            "class Mixin:\n    def mixed(self) -> int: ...\n",
        ]],
    ),
    (
        "lib/tests/helper.py",
        &[&[
            "from pkg import Base\nhelp = Base()\n",
            "def help(): return 1\n",
        ]],
    ),
    (
        "lib/tests/other.py",
        &[&[
            "import outside\noutside.pkg_part.run; outside.run; dict(width=1)\n",
            "from test_pkg import some\nsome.run\n",
        ]],
    ),
    ("tests/helper.py", &[&["class help:\n    part = 1\n"]]),
    ("pkg/base.py", &[&["class Base:\n    def run(self): ...\n"]]),
    (
        "lib/src/space/inner.py",
        &[&[
            "from pkg.base import Base as Inner\n",
            "Inner: 'Base' = 1\n",
        ]],
    ),
    (
        "lib/tests/test_all.py",
        &[
            &[
                "import pkg, pkg.base\nfrom pkg import *\n",
                "from pkg.base import *\nfrom pkg import Base, tools\nimport pkg\n",
                "from pkg import Base as Base\nfrom pkg.tools import *\nimport pkg.tools as pkg\n",
            ],
            &[
                "from helper import help\n",
                "import helper, space.inner\nhelp = helper.help\n",
                "from space.inner import Inner as help\n",
            ],
            &[
                "class Own(Base):\n    def run(self): return super().run()\n    def go(self): self.size = self.part = 1; self.width; self.other\n",
                "class Own(Base, tools.Mixin):\n    size = 2\n",
                "class Own(pkg.base.Base, value=1): pass\n",
            ],
            &[
                "one = Own(width=1, height=2, value=3)\none.run().turn().turn()\none.size.turn(); one.part.turn(); one.mixed(); one.value.run(); one.other\n",
            ],
            &[
                "make(value=1).run(); build().run(); make().part.turn()\nfor each in one: each.turn()\none().turn()\n",
            ],
            &[
                "def make(run=make): run().part\nfrom pkg.tools import *\nmake().run(); Base().turn()\n",
                "class Own(Own):\n    first = one\n    class Inner(Own, metaclass=pkg.base.Meta): part = one\none = 1\nOwn.Inner.part.run(); Own.first.run()\n",
            ],
            &[
                "one.part = one; tools.change(one); one.part.run(); one.go().turn()\n",
                "one.size = Base(); one.go(); one.size.run()\npkg.base.make = pkg.tools\n",
            ],
            &["Kind.ONE.run(); Kind.ONE.value; pkg.base.ONE.run(); Base.turn(); Base.run().part\n"],
            &[
                "help.run(); help().part; tools.wraps_it(Base).run(); tools.added(); pkg.tools._hidden(); _hidden()\n",
            ],
            &[
                "async def main(x):\n    async for each in one.run(): each.turn()\n    x.turn(); x.mixed(); x.size\n",
            ],
        ],
    ),
];

fn texts(files: &[(&str, &str)]) -> Texts {
    let files = files.iter();
    files
        .map(|(path, text)| ((*path).to_owned(), (*text).to_owned()))
        .collect()
}

/// Every file with the first variant of all its parts.
fn project() -> Texts {
    let files = PARTS.iter();
    let files = files.map(|(path, parts)| {
        let parts = parts.iter().map(|variants| variants[0]);
        ((*path).to_owned(), parts.collect::<String>())
    });
    files.collect()
}

#[test]
fn an_edit_leads_to_the_same_as_a_fresh_run() {
    check::edits(&Python, PARTS, 10);
}

#[test]
fn code_that_only_moves_changes_nothing_elsewhere() {
    check::moves(&Python, &project());
}

#[test]
fn an_unreadable_file_could_contain_anything() {
    // An attribute that a class sets itself counts as its own although a base is not known, and a
    // stub is enough without its module.
    let except = ["lib/src/pkg/base.py", "lib/src/pkg/tools.py"];
    check::unreadable_files(&Python, &project(), &except);
}

#[test]
fn broken_code_and_states_are_survived() {
    check::broken_code(&Python, &project(), 60);
    check::broken_states(&Python, &project(), 100);
}

const NESTED: &str = "class A:\n    x: A\n    def y(self, z=None) -> A: ...\nclass B:\n    x: B\n    def y(self) -> B: ...\n    z = 1\ndef x(z) -> A: ...\ny = 1\nz = A()\n";

#[test]
fn expressions_that_are_nested_too_deep_stay_open() {
    check::nesting(&Python, |depth| {
        let (open, calls) = ("(".repeat(depth), "x(".repeat(depth));
        let (close, end) = (".x)".repeat(depth), ")".repeat(depth));
        let (chain, inner) = (".y().x".repeat(depth), "z.y(z=".repeat(depth));
        let app = format!("{NESTED}{open}z{close}.y()\n{calls}z{end}.x\nz{chain}\n{inner}z{end}\n");
        texts(&[("app.py", &app)])
    });
    check::nesting(&Python, |depth| {
        let (lists, ends) = ("[".repeat(depth), "]".repeat(depth));
        let (first, not) = ("[0]".repeat(depth), "not ".repeat(depth));
        let (either, lambdas) = ("z.x or ".repeat(depth), "lambda: ".repeat(depth));
        let calls = "()".repeat(depth);
        let choices = "z.x if z else ".repeat(depth);
        let app = format!(
            "{NESTED}{lists}z{ends}{first}.x.y()\n{not}z.x\n({either}z).x\n({lambdas}z.x){calls}.x\n({choices}z.x).y()\n"
        );
        texts(&[("app.py", &app)])
    });
}

#[test]
fn types_that_are_nested_too_deep_stay_open() {
    check::nesting(&Python, |depth| {
        let (open, close) = ("list[".repeat(depth), "]".repeat(depth));
        let (first, either) = ("[0]".repeat(depth), "A | ".repeat(depth));
        let optional = "Optional[".repeat(depth);
        let app = format!(
            "from typing import Optional\n{NESTED}def f(\n one\n : {open}A{close},\n two\n : {either}A,\n three\n : {optional}A{close}):\n    \
             one{first}.x.y()\n    two.x.y()\n    three.x.y()\n"
        );
        texts(&[("app.py", &app)])
    });
}

#[test]
fn blocks_that_are_nested_too_deep_stay_open() {
    let nested = |heads: &'static [&'static str]| {
        move |depth: usize| {
            // Lines with many spaces make the text too long.
            let depth = depth.min(600);
            let mut app = NESTED.to_owned();
            for level in 0..depth {
                let head = heads[level % heads.len()].replace('#', &level.to_string());
                app += &format!("{:level$}{head}\n{:level$} z.x.y()\n", "", "");
            }
            for level in (0..depth).rev() {
                app += &format!("{:level$} z.y().x\n", "");
            }
            texts(&[("app.py", &app)])
        }
    };
    check::nesting(&Python, nested(&["if z:", "while z.x:", "with z.y():"]));
    check::nesting(&Python, nested(&["def f#():", "class C#:", "def g#():"]));
}

/// What the names in the last line lead to.
fn last_links(app: &str) -> String {
    let run = check::run(&Python, &texts(&[("app.py", app)]), None);
    let document = &run.documents["app.py"];
    let last = app.trim_end().matches('\n').count() as u32;
    let here = document.occurrences.iter();
    let here = here.filter(|occurrence| occurrence.place.start_line == last);
    let symbols = here.map(|occurrence| document.symbols[occurrence.symbol as usize].as_str());
    let symbols = symbols.map(|symbol| match symbol.starts_with("frigg open ") {
        true => "?",
        false => symbol.rsplit('/').next().unwrap_or(symbol),
    });
    symbols.collect::<Vec<_>>().join(" ")
}

#[test]
fn definitions_that_lead_to_each_other_end() {
    let chain = |depth: usize, line: fn(usize) -> String, last: &str| {
        let lines = (0..depth).map(line).collect::<String>();
        last_links(&format!(
            "{NESTED}{lines}{}",
            last.replace('#', &depth.to_string())
        ))
    };
    let function = |number| format!("def f{number}(): return f{}()\n", number + 1);
    let class = |number| format!("class C{number}(C{}): ...\n", number + 1);
    let value = |number| format!("v{number} = lambda: v{}\n", number + 1);
    for depth in [3, 30, 300, 3_000, 30_000] {
        let found = chain(depth, function, "def f#(): return z\nf0().x.y()\n");
        // Of code that takes too long, nothing is known.
        assert!(
            ["f0(). A#x. A#y().", "? ? ?"].contains(&found.as_str()),
            "{depth}: {found}"
        );
        let found = chain(depth, class, "class C#(A): ...\nC0().x.y()\n");
        assert!(
            ["C0# A#x. A#y().", "C0# ? ?"].contains(&found.as_str()),
            "{depth}: {found}"
        );
        let found = chain(depth, value, "v# = z\nv0().x\n");
        assert_eq!(found, "v0. ?", "{depth}");
    }
    // The last one leads back to the first.
    for depth in [1, 2, 3_000] {
        let found = chain(depth, function, "def f#(): return f0()\nf0().x.y()\n");
        assert_eq!(found, "f0(). ? ?", "{depth}");
        let found = chain(depth, class, "class C#(C0): ...\nC0().x.y()\n");
        assert_eq!(found, "C0# ? ?", "{depth}");
    }
}
