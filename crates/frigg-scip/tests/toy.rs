//! A small language that uses all of the crate, as an example and to test it.
//!
//! Every file is a module. A line declares something, an indented line belongs to what is above it,
//! and everything after `=` or `do` is code:
//!
//! ```text
//! use shapes
//! type Circle : Shape
//!   size : Square
//!   grow() : Circle
//! make() : Circle
//!   do make().grow().size
//! ```

use std::ops::Range;

use frigg_scip::check::{self, Run, Texts, run};
use frigg_scip::{
    Budget, Definition, Key, Language, Name, Role, Source, Suffix, SymbolKind, Symbols, View,
    Writer, stored, written,
};
use rustc_hash::FxHashMap;

struct Toy;

stored! {
    /// What a file says.
    struct Facts {
        /// The name in a manifest.
        package: Option<Box<str>>,
        uses: Vec<Box<str>>,
        items: Vec<Item>,
        /// Steps that putting the project together takes, and those of every question about the file.
        waste: u32,
        answer_waste: u32,
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Kind { Type, Field, Function, Method }

    struct Item {
        name: Box<str>,
        kind: Kind,
        /// The base of a type, or the type of anything else.
        ty: Option<Box<str>>,
        members: Vec<Item>,
    }

    #[derive(Clone, PartialEq, Eq, Hash)]
    enum Question {
        /// The module that a path stands for.
        Module(Name),
        /// What a name means in a module.
        Scope { module: Key, name: Name },
        /// What a name means behind something of this type.
        Member { of: Key, name: Name },
        /// What a declaration says about itself.
        Declared(Key),
    }
}

written! {
    #[derive(Clone)]
    enum Answer<'p> {
        /// The module and everything that it declares, in the order of the text.
        Module(&'p (Key, Vec<Key>)),
        Key(Key),
        /// Several things have the name.
        Unclear,
        Declared(&'p Declared),
    }

    struct Declared {
        /// The type of a value, or the base of a type.
        ty: Option<Key>,
        is_outside: bool,
    }
}

#[derive(Default)]
struct Project {
    modules: FxHashMap<Name, (Key, Vec<Key>)>,
    waste: FxHashMap<Name, u32>,
    scopes: FxHashMap<(Key, Name), Vec<Key>>,
    members: FxHashMap<(Key, Name), Vec<Key>>,
    declared: FxHashMap<Key, Declared>,
}

/// A part of a line: a name or a sign.
fn tokens(line: &str, start: usize) -> impl Iterator<Item = Range<usize>> {
    let is_word = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_' || !byte.is_ascii();
    let bytes = line.as_bytes();
    let mut at = 0;
    std::iter::from_fn(move || {
        while bytes.get(at).is_some_and(u8::is_ascii_whitespace) {
            at += 1;
        }
        let first = at;
        while bytes.get(at).copied().is_some_and(is_word) {
            at += 1;
        }
        at += usize::from(at == first && at < bytes.len());
        (at > first).then(|| start + first..start + at)
    })
}

/// A line that declares something.
struct Line {
    is_inside: bool,
    is_function: bool,
    name: Range<usize>,
    ty: Option<Range<usize>>,
}

enum Statement {
    Declares(Line),
    Uses(Range<usize>),
    /// What comes after `do`.
    Code(Vec<Range<usize>>),
    Wastes(&'static str, u32),
    Package(Range<usize>),
}

fn statements(text: &str) -> impl Iterator<Item = Statement> {
    let mut start = 0;
    let lines = text.split_inclusive('\n').map(move |line| {
        start += line.len();
        (start - line.len(), line)
    });
    lines.filter_map(|(start, line)| {
        let mut all = tokens(line, start);
        let mut first = all.next()?;
        let word = |range: &Range<usize>| text.get(range.clone());
        let is_inside = first.start > start;
        match word(&first)? {
            "use" => return all.next().map(Statement::Uses),
            "package" => return all.next().map(Statement::Package),
            "do" => return Some(Statement::Code(all.collect())),
            "waste" => {
                let what = ["declare", "project", "answer", "resolve"];
                let word = all.next().and_then(|what| word(&what))?;
                let what = what.into_iter().find(|what| *what == word)?;
                let steps = text.get(all.next()?)?.parse().ok()?;
                return Some(Statement::Wastes(what, steps));
            }
            "type" => first = all.next()?,
            _ if !is_inside && !line.contains('(') => return None,
            _ => {}
        }
        let is_function = line.contains('(');
        let ty = all.skip_while(|range| word(range) != Some(":")).nth(1);
        Some(Statement::Declares(Line {
            is_inside,
            is_function,
            name: first,
            ty,
        }))
    })
}

fn module_name(path: &str) -> Name {
    let name = path.rsplit('/').next().unwrap_or(path);
    Name::of(name.strip_suffix(".toy").unwrap_or(name))
}

/// The modules in which a file looks for a name, one after the other: its own, those that it uses,
/// and the library. `None` stands for a module of which nothing is known.
fn visible<'t>(
    path: &str,
    uses: impl Iterator<Item = &'t str>,
    module: impl Fn(Name) -> Option<Key>,
) -> Vec<Option<Key>> {
    let names = std::iter::once(module_name(path)).chain(uses.map(Name::of));
    names.chain([Name::of("std")]).map(module).collect()
}

/// Looks for a name. When it is not in the modules before one that is not known, it could be
/// something of that module, and also when several things have the name.
fn look_up<'p>(
    modules: &[Option<Key>],
    find: impl Fn(Key) -> Option<Answer<'p>>,
) -> Option<Answer<'p>> {
    modules.iter().find_map(|module| match module {
        Some(module) => find(*module),
        None => Some(Answer::Unclear),
    })
}

fn one<'p>(keys: &[Key]) -> Answer<'p> {
    match *keys {
        [key] => Answer::Key(key),
        _ => Answer::Unclear,
    }
}

impl Language for Toy {
    const NAME: &'static str = "toy";
    const VERSION: u64 = 1;

    type Facts = Facts;
    type Project = Project;
    type Question = Question;
    type Answer<'p> = Answer<'p>;

    fn role(&self, path: &str) -> Option<Role> {
        match path.rsplit_once('.')?.1 {
            "toy" => Some(Role::Source),
            "project" => Some(Role::Manifest),
            _ => None,
        }
    }

    fn library(&self) -> &[(&str, &str)] {
        &[("std.toy", "type Text\n  trim() : Text\n")]
    }

    fn declare(&self, _: &str, text: &str, budget: &Budget) -> Option<Facts> {
        let mut facts = Facts {
            package: None,
            uses: Vec::new(),
            items: Vec::new(),
            waste: 0,
            answer_waste: 0,
        };
        let written = |range: Range<usize>| Box::<str>::from(&text[range]);
        for statement in statements(text) {
            if !budget.spend(1) {
                break;
            }
            match statement {
                Statement::Uses(name) => facts.uses.push(written(name)),
                Statement::Package(name) => facts.package = Some(written(name)),
                Statement::Declares(line) => {
                    let is_type = text[..line.name.start].ends_with("type ");
                    let mut item = Item {
                        name: written(line.name),
                        kind: match (is_type, line.is_function) {
                            (true, _) => Kind::Type,
                            (_, true) => Kind::Function,
                            _ => Kind::Field,
                        },
                        ty: line.ty.map(written),
                        members: Vec::new(),
                    };
                    match facts.items.last_mut() {
                        Some(around) if line.is_inside => {
                            if item.kind == Kind::Function {
                                item.kind = Kind::Method;
                            }
                            around.members.push(item);
                        }
                        _ => facts.items.push(item),
                    }
                }
                Statement::Code(_) => {}
                Statement::Wastes("declare", steps) => _ = budget.spend(steps as usize),
                Statement::Wastes("project", steps) => facts.waste = steps,
                Statement::Wastes("answer", steps) => facts.answer_waste = steps,
                Statement::Wastes(..) => {}
            }
        }
        Some(facts)
    }

    fn project(
        &self,
        sources: Vec<Source<Facts>>,
        symbols: &mut Symbols,
        budget: &Budget,
    ) -> Project {
        let mut project = Project::default();
        let known = || sources.iter().filter_map(|source| source.facts.as_ref());
        let package = known().find_map(|facts| facts.package.as_deref());
        let package = symbols.package(package.unwrap_or_default());
        let mut waiting = Vec::new();
        for (number, source) in sources.iter().enumerate() {
            // No file finds a module that is not known, so names from it stay open.
            let Some(facts) = &source.facts else {
                continue;
            };
            if !budget.spend(facts.waste as usize + 1) {
                break;
            }
            let module = symbols.share(package, Suffix::Namespace, &source.path);
            let mut keys = Vec::new();
            let all = facts.items.iter().flat_map(|item| {
                let members = item.members.iter().map(move |member| (Some(item), member));
                std::iter::once((None, item)).chain(members)
            });
            let mut around_key = module;
            for (around, item) in all {
                if !budget.spend(1) {
                    break;
                }
                let suffix = match item.kind {
                    Kind::Type => Suffix::Type,
                    Kind::Field => Suffix::Term,
                    Kind::Function | Kind::Method => Suffix::Method,
                };
                let place = if around.is_some() { around_key } else { module };
                let key = symbols.add(place, suffix, &item.name);
                let name = Name::of(&item.name);
                let names = match around {
                    Some(_) => &mut project.members,
                    None => &mut project.scopes,
                };
                names.entry((place, name)).or_default().push(key);
                if around.is_none() {
                    around_key = key;
                }
                keys.push(key);
                waiting.push((number, key, item.ty.as_deref()));
            }
            let name = module_name(&source.path);
            project.modules.insert(name, (module, keys));
            project.waste.insert(name, facts.answer_waste);
        }
        // All names are known now, so types can refer to later files.
        let modules = sources.iter().map(|source| {
            let facts = source.facts.iter();
            let uses = facts.flat_map(|facts| facts.uses.iter().map(|name| &**name));
            visible(&source.path, uses, |name| {
                Some(project.modules.get(&name)?.0)
            })
        });
        let modules = modules.collect::<Vec<_>>();
        for (number, key, ty) in waiting {
            let found = ty.and_then(|ty| {
                let find = |module| {
                    project
                        .scopes
                        .get(&(module, Name::of(ty)))
                        .map(|keys| one(keys))
                };
                look_up(&modules[number], find)
            });
            let declared = Declared {
                ty: match found {
                    Some(Answer::Key(ty)) => Some(ty),
                    _ => None,
                },
                is_outside: number < self.library().len(),
            };
            project.declared.insert(key, declared);
        }
        project
    }

    fn answer<'p>(
        &self,
        project: &'p Project,
        question: &Question,
        budget: &Budget,
    ) -> Option<Answer<'p>> {
        match *question {
            Question::Module(name) => {
                let module = project.modules.get(&name)?;
                let has_time = budget.spend(project.waste[&name] as usize);
                has_time.then_some(Answer::Module(module))
            }
            Question::Scope { module, name } => {
                project.scopes.get(&(module, name)).map(|keys| one(keys))
            }
            Question::Member { of, name } => {
                let mut at = of;
                // Types can have each other as base.
                while budget.spend(1) {
                    if let Some(found) = project.members.get(&(at, name)) {
                        return Some(one(found));
                    }
                    at = project.declared.get(&at)?.ty?;
                }
                None
            }
            Question::Declared(key) => project.declared.get(&key).map(Answer::Declared),
        }
    }

    fn resolve(&self, path: &str, text: &str, view: &View<'_, Self>, out: &mut Writer<'_, Self>) {
        let Some(Answer::Module((module, keys))) = view.ask(Question::Module(module_name(path)))
        else {
            return;
        };
        out.define(0..0, *module, Definition::new(path, SymbolKind::Module));
        let mut keys = keys.iter();
        let mut lines = Vec::new();
        for statement in statements(text) {
            if let Statement::Declares(line) = &statement
                && let Some(key) = keys.next()
            {
                let mut definition =
                    Definition::new(&text[line.name.clone()], SymbolKind::Function);
                let ty = match view.ask(Question::Declared(*key)) {
                    Some(Answer::Declared(declared)) => declared.ty,
                    _ => None,
                };
                let is_type = text[..line.name.start].ends_with("type ");
                if is_type {
                    definition.kind = SymbolKind::Class;
                    definition.implements = ty.as_slice();
                } else {
                    definition.of_type = ty;
                }
                out.define(line.name.clone(), *key, definition);
            }
            lines.push(statement);
        }

        let find_module = |name| match view.ask(Question::Module(name)) {
            Some(Answer::Module((module, _))) => Some(*module),
            _ => None,
        };
        let uses = lines.iter().filter_map(|statement| match statement {
            Statement::Uses(name) => Some(name),
            _ => None,
        });
        for at in uses.clone() {
            match find_module(Name::of(&text[at.clone()])) {
                Some(module) => out.refer(at.clone(), module),
                None => out.open(at.clone()),
            }
        }
        let modules = visible(path, uses.map(|at| &text[at.clone()]), find_module);
        let mut code = Code {
            text,
            view,
            out,
            modules,
            tokens: [].iter(),
        };
        for statement in &lines {
            match statement {
                Statement::Declares(line) => code.read(line.ty.as_slice()),
                Statement::Code(tokens) => code.read(tokens),
                Statement::Wastes("resolve", steps) => {
                    _ = view.budget().spend(*steps as usize);
                }
                _ => {}
            }
        }
    }
}

/// Goes through code and says what its names refer to.
struct Code<'a, 'v, 'w> {
    text: &'a str,
    view: &'a View<'v, Toy>,
    out: &'a mut Writer<'w, Toy>,
    modules: Vec<Option<Key>>,
    /// What comes next.
    tokens: std::slice::Iter<'a, Range<usize>>,
}

fn is_name(word: &str) -> bool {
    word.starts_with(char::is_alphabetic)
}

impl<'a, 'v> Code<'a, 'v, '_> {
    fn read(&mut self, tokens: &'a [Range<usize>]) {
        self.tokens = tokens.iter();
        // There can be more `)` than `(`.
        while !self.tokens.as_slice().is_empty() {
            self.chain();
        }
    }

    /// Names behind each other, up to the end or a `)`. Returns the type of the last one.
    fn chain(&mut self) -> Option<Key> {
        let (text, view) = (self.text, self.view);
        let mut before = None;
        let mut is_first = true;
        while let Some(at) = self.tokens.next() {
            match &text[at.clone()] {
                "(" => {
                    let inner = view.budget().deeper(|| self.chain());
                    if inner.is_none() {
                        self.open_part();
                    }
                    // `f(x)` is about `f`, and `(x)` is about `x`.
                    if is_first {
                        (before, is_first) = (inner.flatten(), false);
                    }
                }
                ")" => break,
                word if is_name(word) => {
                    let name = Name::of(word);
                    let found = match before {
                        _ if is_first => self.scope(name),
                        Some(of) => view.ask(Question::Member { of, name }),
                        // Whatever is before the name is not known.
                        None => Some(Answer::Unclear),
                    };
                    (before, is_first) = (self.link(at, found), false);
                }
                _ => {}
            }
        }
        before
    }

    /// Goes to the `)` that belongs to the last `(` when the code between them is too deep. This
    /// does not call itself, and nothing is known about the names.
    fn open_part(&mut self) {
        let mut depth = 1;
        while depth > 0
            && let Some(at) = self.tokens.next()
        {
            match &self.text[at.clone()] {
                "(" => depth += 1,
                ")" => depth -= 1,
                word if is_name(word) => self.out.open(at.clone()),
                _ => {}
            }
        }
    }

    fn scope(&self, name: Name) -> Option<Answer<'v>> {
        look_up(&self.modules, |module| {
            self.view.ask(Question::Scope { module, name })
        })
    }

    /// Says what a name refers to, and returns the type of that.
    fn link(&mut self, at: &Range<usize>, found: Option<Answer<'v>>) -> Option<Key> {
        let key = match found {
            Some(Answer::Key(key)) => key,
            Some(_) => {
                self.out.open(at.clone());
                return None;
            }
            None => {
                self.out.outside(at.clone());
                return None;
            }
        };
        let (ty, is_outside) = match self.view.ask(Question::Declared(key)) {
            Some(Answer::Declared(declared)) => (declared.ty, declared.is_outside),
            _ => (None, false),
        };
        match is_outside {
            true => self.out.outside(at.clone()),
            false => self.out.refer(at.clone(), key),
        }
        ty
    }
}

fn texts(files: &[(&str, &str)]) -> Texts {
    let files = files.iter();
    files
        .map(|(path, text)| ((*path).to_owned(), (*text).to_owned()))
        .collect()
}

fn document(run: &Run, path: &str) -> String {
    run.documents[path].to_string()
}

fn project() -> Texts {
    texts(&[
        ("toy.project", "package shop\n"),
        (
            "app.toy",
            "use shapes\nstart() : Circle\n  do start().grow().label.trim().trim()\n  do missing\n",
        ),
        (
            "shapes.toy",
            "type Shape\n  grow() : Square\ntype Circle : Shape\n  size : Square\ntype Square : Shape\n  label : Text\n",
        ),
        ("notes.txt", "type Nothing\n"),
    ])
}

#[test]
fn names_lead_through_the_files() {
    let run = run(&Toy, &project(), None);
    assert_eq!(run.documents.len(), 2);
    assert_eq!(
        document(&run, "app.toy"),
        "\
1:1-1 = frigg toy shop . `app.toy`/ Module
1:5-11 -> frigg toy shop . `shapes.toy`/
2:1-6 = frigg toy shop . `app.toy`/start(). Function of frigg toy shop . `shapes.toy`/Circle#
2:11-17 -> frigg toy shop . `shapes.toy`/Circle#
3:6-11 -> frigg toy shop . `app.toy`/start().
3:14-18 -> frigg toy shop . `shapes.toy`/Shape#grow().
3:21-26 -> frigg toy shop . `shapes.toy`/Square#label.
"
    );
}

const PARTS: &[(&str, &[&[&str]])] = &[
    ("toy.project", &[&["package shop\n", "package store\n"]]),
    (
        "app.toy",
        &[
            &["use shapes\n", "use other\n"],
            &["use other\n"],
            &["type Square\n  label : Text\n"],
            &[
                "start() : Circle\n",
                "start() : Square\n",
                "start() : Text\n",
            ],
            &["  do start().grow().label.trim()\n"],
            &["  do Circle\n  do start().size.grow().size\n"],
            &["waste resolve 3000000\n", "waste resolve 1000000\n"],
            &["  do start().grow()\n"],
        ],
    ),
    (
        "shapes.toy",
        &[
            &["use other\n"],
            &["waste answer 900000\n", "waste answer 500000\n"],
            &[
                "type Shape\n",
                "type Shape : Circle\n",
                "type Shape : Loop\n",
            ],
            &[
                "  grow() : Square\n",
                "  grow() : Circle\n",
                "  size : Shape\n",
            ],
            &[
                "type Circle : Shape\n",
                "type Circle : Square\n",
                "type Circle\n",
            ],
            &["  size : Square\n", "  size : Text\n"],
            &["type Square : Shape\n", "type Square : Circle\n"],
            &["  label : Text\n", "  label() : Circle\n"],
            &["type Circle\n  size : Shape\n"],
        ],
    ),
    (
        "other.toy",
        &[
            &[
                "type Circle\n  grow() : Square\n",
                "type Text\n  trim() : Text\n",
            ],
            &["type Loop : Loop\n"],
            &["waste declare 3000000\n"],
            &["waste project 9000000\n"],
            &["waste answer 900000\n", "waste answer 500000\n"],
            &["type Square\n  size : Square\n"],
        ],
    ),
];

#[test]
fn an_edit_leads_to_the_same_as_a_fresh_run() {
    check::edits(&Toy, PARTS, 60);
}

#[test]
fn code_that_only_moves_changes_nothing_elsewhere() {
    check::moves(&Toy, &project());
}

/// The names of all symbols that a file refers to, with a question mark if they are open.
fn links(run: &Run, path: &str) -> String {
    let document = &run.documents[path];
    let references = document.occurrences.iter();
    let references = references.filter(|occurrence| !occurrence.is_definition);
    let names = references.map(|occurrence| {
        let symbol = document.symbols[occurrence.symbol as usize].as_str();
        let is_sign = |sign: char| !sign.is_alphanumeric();
        let name = symbol.trim_end_matches(is_sign).rsplit(is_sign).next();
        let is_open = symbol.starts_with("frigg open ");
        format!(
            "{}{}",
            name.unwrap_or_default(),
            if is_open { "?" } else { "" }
        )
    });
    names.collect::<Vec<_>>().join(" ")
}

#[test]
fn a_spent_budget_leaves_names_open() {
    let code = "  do start().size\n";
    let run_with = |line: &str, in_other: &str| {
        let app = format!("use other\nstart() : Circle\n{code}{line}{code}");
        let other = format!("type Circle\n  size : Circle\n{in_other}");
        let texts = texts(&[("app.toy", &app), ("other.toy", &other)]);
        let run = run(&Toy, &texts, None);
        let definitions = run
            .documents
            .values()
            .flat_map(|document| &document.occurrences);
        let definitions = definitions.filter(|occurrence| occurrence.is_definition);
        (
            links(&run, "app.toy"),
            definitions.count(),
            run.summary.unfinished,
        )
    };
    let expected = |links: &str, definitions: usize, unfinished: usize| {
        (links.to_owned(), definitions, unfinished)
    };
    assert_eq!(
        run_with("", ""),
        expected("toy Circle start size start size", 5, 0)
    );

    let in_file = run_with("waste resolve 3000000\n", "");
    assert_eq!(
        in_file,
        expected("toy Circle start size start? size?", 5, 1)
    );

    // Putting the project together stopped before what the other file declares.
    let in_project = run_with("", "waste project 9000000\n");
    assert_eq!(
        in_project,
        expected("other? Circle? start? size? start? size?", 3, 2)
    );

    // Whatever comes from the other file can be something else then.
    let in_declarations = run_with("", "waste declare 3000000\n");
    assert_eq!(
        in_declarations,
        expected("other? Circle? start size? start size?", 3, 1)
    );

    // Nothing has the name, and the types have each other as base.
    let app = "use other\nstart() : One\n  do start()\n  do start().size\n  do start()\n";
    let other = "type One : Two\ntype Two : One\n";
    let run = run(
        &Toy,
        &texts(&[("app.toy", app), ("other.toy", other)]),
        None,
    );
    assert_eq!(links(&run, "app.toy"), "toy One start start size? start?");
}

#[test]
fn code_that_is_nested_too_deep_stays_open() {
    check::nesting(&Toy, |depth| {
        let (open, close) = ("(".repeat(depth), ").size".repeat(depth));
        let calls = "start(".repeat(depth);
        let app = format!(
            "type Circle\n  size : Circle\nstart() : Circle\nsize() : Circle\n  \
             do {open}start(){close}\n  do {calls}start(){close}\n"
        );
        texts(&[("app.toy", &app)])
    });
}

#[test]
fn broken_code_and_states_are_survived() {
    check::broken_code(&Toy, &project(), 200);
    check::broken_states(&Toy, &project(), 500);
}
