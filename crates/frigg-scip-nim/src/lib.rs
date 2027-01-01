//! Resolves Nim references against repository sources and bundled standard library declarations.
//!
//! Lookup follows source order and ignores underscores and ASCII case after the first
//! character of an identifier. Argument types, constraints and scope determine overload rank.
//!
//! # Known limits
//!
//! - External packages can shadow repository values or supply better overloads.
//! - Macros and templates can generate names that shadow existing bindings. Other
//!   modules and late-bound template references can miss declarations injected
//!   by a module-level template call.
//! - Arguments forwarded to `mapIt(code)` or substituted after a dot (`x.name`)
//!   may resolve in the caller's scope instead of to `it` or a field.
//! - Pragmas applied via `push`, such as `dirty`, are not propagated to routines.
//! - `export name` uses the first matching module and can miss re-exported overloads.
//!   `export module` ignores imports in other files of the same module.
//! - Included declarations are visible before the `include`. A conditional `{.all.}`
//!   alongside a plain import can expose private names unconditionally.
//! - Explicit hook calls such as `` `=sink` `` can link to `system` instead of a
//!   private hook in the type's module.
//! - Overload resolution does not fold `1 + 2` to a literal (favoring `Natural`
//!   over `int8`) or preserve mutability through a `sink` alias (`A` over `var A`).
//! - Ranking can differ for `seq[T]` (`T: int`) versus `var seq[T]` (`T: SomeInteger`),
//!   `varargs[string]` versus `openArray[char]`, and `varargs[typed]` or
//!   `varargs[untyped]` versus a type parameter, open array or `cstring`.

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

/// Indexes `.nim` and `.nims` sources with [`frigg_scip::update`].
/// Reads module search paths from `nim.cfg`, NimScript and Nimble manifests
/// without executing scripts or invoking the Nim compiler.
#[derive(Debug, Clone, Copy, Default)]
pub struct Nim;

impl Language for Nim {
    const NAME: &'static str = "nim";
    const VERSION: u64 = 29;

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
        // Stored facts omit byte spans. Rebuild them from the current source for SCIP ranges.
        let facts = lower::declare_tree(path, text, &tree, view.budget());
        let world = Seen(view);
        let mut engine = Engine::new(&world, Name::of(path), text);
        if let Some(facts) = &facts {
            engine.read(tree.root_node(), facts);
        }
        write(path, text, tree.root_node(), engine, out);
    }
}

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
    for &(start, end, id) in &engine.interpolations {
        out.refer(range((start, end)), target(id));
    }
    for (start, _, mention) in &engine.mentions {
        // A template argument may both define a local and read its previous value.
        // Only conflicting references at that offset leave the input open.
        said.entry(*start)
            .and_modify(|known| {
                if known.get_or_insert(*mention) != mention {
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
        if at.start < end {
            continue;
        }
        // An implicit bracket call occupies just `[`, never the receiver or
        // the indices. Unmentioned brackets include built-ins and type syntax.
        if node.kind() == "["
            && let Some(index) = node.parent().filter(|index| index.k() == Kind::Bracket)
        {
            match said.get(&(at.start as u32)) {
                Some(Some(Mention::Refer(id))) => out.refer(at, target(*id)),
                Some(Some(Mention::Open)) => {
                    let setter = index.field_name() == Some("left")
                        && index
                            .parent()
                            .is_some_and(|parent| parent.k() == Kind::Assignment);
                    out.open_as(at, if setter { "[]=" } else { "[]" });
                }
                _ => {}
            }
            continue;
        }
        if !is_name && node.k() != Kind::Operator {
            continue;
        }
        match said.get(&(at.start as u32)) {
            Some(None) => {}
            Some(Some(Mention::Refer(id))) => out.refer(at.clone(), target(*id)),
            Some(Some(Mention::Outside)) => out.outside(at.clone()),
            Some(Some(Mention::Open)) => out.open(at.clone()),
            Some(Some(Mention::Nowhere)) => say_known(node, out),
            None if node.parts().count() < 2 => say_known(node, out),
            // Components of a backtick-quoted name may resolve independently.
            None => continue,
        }
        end = at.end;
    }
}

struct Seen<'v, 'p>(&'v View<'p, Nim>);

impl<'p> World<'p> for Seen<'_, 'p> {
    fn ask(&self, question: Question) -> Option<Answer<'p>> {
        self.0.ask(question)
    }

    fn budget(&self) -> &Budget {
        self.0.budget()
    }
}
