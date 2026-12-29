//! Finds what the names in the Lua files of a repository refer to.
//!
//! Lua declares nothing: a table gets its fields wherever code assigns them, and what a variable
//! holds can come from anywhere. So this works like a small interpreter that runs all code once and
//! keeps, for every expression, the few tables and functions that it can be.
//!
//! 1. [`lower`] writes down what a file says as [`Facts`](facts::Facts): expressions, assignments,
//!    and the types of annotations as LuaCATS describes them.
//! 2. [`project`] goes over all files again and again, until nothing new is found out about what
//!    their expressions are. [`eval`] does this for one file.
//! 3. [`links`] says what each name of a file means then.
//!
//! If an expression can be more than four things, or something that the code does not show, then
//! the names behind it stay open.

mod annotations;
mod eval;
mod facts;
mod keys;
mod library;
mod links;
mod lower;
mod modules;
mod project;
mod syntax;
mod value;
mod world;

use std::sync::Arc;

use frigg_scip::{Budget, Guess, Language, Name, Role, Source, Symbols, View, Writer, stored};

use facts::Facts;
use links::Links;
use project::Project;

/// The language Lua, for [`frigg_scip::update`].
///
/// Reads the manifests of LuaRocks packages and the settings of `lua-language-server` for the names
/// of modules.
#[derive(Debug, Clone, Copy, Default)]
pub struct Lua;

stored! {
    #[derive(Debug, Clone, PartialEq, Eq, Hash)]
    pub enum Question {
        /// What the names of the file with this path mean. Only the file itself asks.
        Links(Name),
    }
}

impl Language for Lua {
    const NAME: &'static str = "lua";
    const VERSION: u64 = 2;

    type Facts = Facts;
    type Project = Project;
    type Question = Question;
    type Answer<'p> = Arc<Links>;

    fn role(&self, path: &str) -> Option<Role> {
        let name = path.rsplit('/').next().unwrap_or(path);
        if name.ends_with(".lua") {
            return Some(Role::Source);
        }
        let is_manifest = name.ends_with(".rockspec") || name == ".luarc.json";
        is_manifest.then_some(Role::Manifest)
    }

    fn can_guess(&self, guess: &Guess<'_>) -> bool {
        !library::tables().any(|(_, names)| names.contains(&guess.name))
    }

    fn declare(&self, path: &str, text: &str, budget: &Budget) -> Option<Facts> {
        if path.ends_with(".rockspec") {
            return lower::read_manifest(text, budget);
        }
        if path.ends_with(".json") {
            return Some(lower::read_settings(text));
        }
        lower::lower(text, budget).map(|(facts, _)| facts)
    }

    fn project(
        &self,
        sources: Vec<Source<Facts>>,
        symbols: &mut Symbols,
        budget: &Budget,
    ) -> Project {
        Project::new(sources, symbols, budget)
    }

    fn answer(
        &self,
        project: &Project,
        question: &Question,
        budget: &Budget,
    ) -> Option<Arc<Links>> {
        let Question::Links(path) = question;
        let file = *project.paths.get(path)?;
        let work = project.files[file as usize].facts.size() * LINK_WORK;
        let (links, left) = links::links(project, file, work)?;
        // Without steps for the whole file, nothing of it is known.
        let is_spent = left == 0 || project.world.files[file as usize].is_spent;
        let steps = if is_spent { usize::MAX } else { work - left };
        budget.spend(steps).then(|| Arc::new(links))
    }

    fn resolve(&self, path: &str, text: &str, view: &View<'_, Self>, out: &mut Writer<'_, Self>) {
        let Some((facts, places)) = lower::lower(text, view.budget()) else {
            return;
        };
        let links = view.ask(Question::Links(Name::of(path)));
        links::write(path, text, &facts, &places, links.as_deref(), out);
    }
}

/// How many steps the links of a file can take, for each part of its facts.
const LINK_WORK: usize = 100;
