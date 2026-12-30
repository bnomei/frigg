//! SCIP name resolution for Lua without executing project code.
//!
//! [`lower`] records assignments, expressions and LuaCATS annotations as file-local
//! [`Facts`]. [`project`] evaluates them in rounds because other files can add fields
//! to the same table. [`links`] maps the resulting targets back to source locations.
//! Expressions with more than four candidate values lose their concrete targets.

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

/// Indexes Lua sources for [`frigg_scip::update`], using LuaRocks manifests and
/// `.luarc.json` settings for module resolution.
#[derive(Debug, Clone, Copy, Default)]
pub struct Lua;

stored! {
    #[derive(Debug, Clone, PartialEq, Eq, Hash)]
    pub enum Question {
        /// Only the indexed file requests its own links.
        Links(Name),
    }
}

impl Language for Lua {
    const NAME: &'static str = "lua";
    const VERSION: u64 = 3;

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
        // Discard partial links if either evaluation or linking exhausted its budget.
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

/// Link budget per unit of file facts, separate from project evaluation.
const LINK_WORK: usize = 100;
