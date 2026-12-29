//! Finds what the names in the Nim files of a repository refer to.
//!
//! 1. [`lower`] writes down what a file declares as [`Facts`](facts::Facts): its imports, and the
//!    types, routines and variables of the module as the code writes them.
//! 2. [`project`] finds out which file each `import` means, what every module sees of the others,
//!    and which types the declarations have. [`library`](mod@library) has what the standard
//!    library declares.
//! 3. [`code`] and [`expressions`] go through the code of a file from top to bottom. The
//!    [`engine`] knows what is in scope, and [`overloads`] chooses between routines with the same
//!    name by the types of the arguments.
//!
//! # Known limits
//!
//! These links can be wrong:
//!
//! - A module from a package that is not in the repository could declare anything. Its value can
//!   hide one of ours, and its routine can fit better than one of ours that takes several types.
//!   To keep such names open would cost up to 6 % of the links of a repository.
//! - A macro can declare names around its call, as a template does that puts a name together, such
//!   as `` `a name` ``. What had the name before is linked.
//! - A template can declare its arguments. If it is called at the top of a module, other modules do
//!   not see them. What they see instead is linked, for example a routine that fits less well. The
//!   same happens in a template that looks a name up again around its call.
//! - A template can put the code that it gets into another one that declares a name in it, such as
//!   `mapIt(code)`. An `it` in that code leads to what has the name around the call.
//! - A template can write an argument after a dot. With `template show(x, name: untyped) = echo x.name`,
//!   the second one in `show(a, size)` is a field. What has the name around the call is linked.
//! - A pragma is not seen if `push` gives it to several routines, such as `dirty`.
//! - `export name` leads to the first module that has the name, although one that only hands it on
//!   can have another routine. `export module` in one file of a module does not see an `import` in
//!   another one.
//! - What a file declares that a module includes is also seen before the `include`.
//! - `when a: import one {.all.}` beside `import one` shows what is private in `one` in any case.
//! - If code calls a hook such as `` `=sink` `` itself, and the module of the type has one without
//!   exporting it, that one is meant. The one of `system` is linked.
//! - A number that the compiler computes, as in `f(1 + 2)`, still fits `int8`, and better than
//!   `Natural`. Here it is an `int`, so that the routine for `Natural` is linked.
//! - With `type S = sink A`, a parameter `x: S` can be changed. `f(x)` leads to `f(x: A)` although
//!   `f(x: var A)` is meant.
//! - A few rare pairs of overloads that both fit, about one in 2,500 calls that were tried, such as
//!   `seq[T]` with `T: int` and `var seq[T]` with `T: SomeInteger`. The other one is linked. The
//!   same goes for `varargs[string]` with `openArray[char]` for a string, and for `varargs[typed]` or
//!   `varargs[untyped]` with a type parameter, an open array or a `cstring`.

mod code;
mod engine;
mod expressions;
mod facts;
mod library;
mod lower;
mod modules;
mod overloads;
mod project;
mod syntax;
mod templates;
mod type_names;
mod types;

use std::borrow::Cow;

use frigg_scip::{
    Budget, Definition, Language, Name, Role, Source, SymbolKind, Symbols, Target, View, Writer,
};
use frigg_syntax::Node;
use rustc_hash::FxHashMap;

use engine::{Engine, Mention};
use facts::Facts;
use project::{Answer, Project, Question, World};
use syntax::{Kind, NodeExt};
use types::Id;

/// The language Nim, for [`frigg_scip::update`].
///
/// Reads configurations and the manifests of Nimble packages for the places of modules.
#[derive(Debug, Clone, Copy, Default)]
pub struct Nim;

impl Language for Nim {
    const NAME: &'static str = "nim";
    const VERSION: u64 = 1;

    type Facts = Facts;
    type Project = Project;
    type Question = Question;
    type Answer<'p> = Answer<'p>;

    fn role(&self, path: &str) -> Option<Role> {
        if path.ends_with(".nim") || path.ends_with(".nims") {
            return Some(Role::Source);
        }
        let is_manifest = path.ends_with(".nimble") || path.ends_with("nim.cfg");
        is_manifest.then_some(Role::Manifest)
    }

    fn library(&self) -> &[(&str, &str)] {
        library::modules()
    }

    fn open_name<'n>(&self, written: &'n str) -> Cow<'n, str> {
        syntax::normalized(written)
    }

    fn declare(&self, path: &str, text: &str, budget: &Budget) -> Option<Facts> {
        lower::declare(path, text, budget)
    }

    fn project(
        &self,
        sources: Vec<Source<Facts>>,
        symbols: &mut Symbols,
        budget: &Budget,
    ) -> Project {
        Project::new(sources, symbols, budget)
    }

    fn answer<'p>(
        &self,
        project: &'p Project,
        question: &Question,
        budget: &Budget,
    ) -> Option<Answer<'p>> {
        project.answer(question, budget)
    }

    fn resolve(&self, path: &str, text: &str, view: &View<'_, Self>, out: &mut Writer<'_, Self>) {
        let Some(tree) = syntax::parse(text) else {
            return;
        };
        let facts = lower::declare_tree(path, text, &tree, view.budget());
        let world = Seen(view);
        let mut engine = Engine::new(&world, Name::of(path), text);
        if let Some(facts) = &facts {
            engine.read(tree.root_node(), facts);
        }
        write(path, text, tree.root_node(), engine, out);
    }
}

/// Writes down what is known about a file.
fn write(
    path: &str,
    text: &str,
    root: Node<'_>,
    engine: Engine<'_, '_>,
    out: &mut Writer<'_, Nim>,
) {
    let target = |id: Id| match id {
        Id::Key(key) => Target::Symbol(key),
        Id::Local(number) => Target::Local(number),
    };
    let range = |(start, end): (u32, u32)| start as usize..end as usize;
    if let Some(file) = engine.file {
        let name = path.rsplit('/').next().unwrap_or(path);
        let name = name.rsplit_once('.').map_or(name, |(name, _)| name);
        out.define(0..0, file.module, Definition::new(name, SymbolKind::Module));
    }
    let mut said: FxHashMap<u32, Option<Mention>> = FxHashMap::default();
    for defined in &engine.defined {
        said.insert(defined.at.0, None);
        let definition = Definition {
            name: text.get(range(defined.at)).unwrap_or(""),
            kind: defined.kind,
            implements: &defined.implements,
            of_type: defined.of_type,
        };
        out.define(range(defined.at), target(defined.id), definition);
    }
    for (start, _, mention) in &engine.mentions {
        // If code is read twice with different results then neither is certain.
        said.entry(*start)
            .and_modify(|known| {
                if known.is_some_and(|known| known != *mention) {
                    *known = Some(Mention::Open);
                }
            })
            .or_insert(Some(*mention));
    }
    let say_known = |node: Node<'_>, out: &mut Writer<'_, Nim>| match engine.is_known(node) {
        true => out.open(node.name_range()),
        false => out.outside(node.name_range()),
    };
    let mut end = 0;
    for node in root.descendants() {
        let is_name = matches!(node.k(), Kind::Identifier | Kind::Quoted);
        let at = node.name_range();
        if !is_name && node.k() != Kind::Operator || at.start < end {
            continue;
        }
        match said.get(&(at.start as u32)) {
            Some(None) => {}
            Some(Some(Mention::Refer(id))) => out.refer(at.clone(), target(*id)),
            Some(Some(Mention::Outside)) => out.outside(at.clone()),
            Some(Some(Mention::Open)) => out.open(at.clone()),
            Some(Some(Mention::Nowhere)) => say_known(node, out),
            None if node.parts().count() < 2 => say_known(node, out),
            // The parts of a name in backticks can have meanings of their own.
            None => continue,
        }
        end = at.end;
    }
}

/// The project as one file sees it.
struct Seen<'v, 'p>(&'v View<'p, Nim>);

impl<'p> World<'p> for Seen<'_, 'p> {
    fn ask(&self, question: Question) -> Option<Answer<'p>> {
        self.0.ask(question)
    }

    fn budget(&self) -> &Budget {
        self.0.budget()
    }
}
