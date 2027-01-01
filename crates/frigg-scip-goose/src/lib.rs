#![forbid(unsafe_code)]
//! Goose SCIP name resolution (specification §§7.1, 7.5 and 11.1). Imports apply
//! program-wide. Conflicting targets across programs keep shared references open.
//! In `x.f()`, `x` is the first argument for overload selection. If its type
//! belongs to a named namespace, project lookup starts there.

mod builtins;
mod calls;
mod facts;
mod library;
mod programs;
mod project;
mod resolve;
mod scopes;
mod syntax;
mod types;

use frigg_scip::{Budget, Guess, Language, Role, Source, Symbols, View, Writer};

use facts::Facts;
use project::{Answer, Project, Question};

/// Indexes `.goose` sources with [`frigg_scip::update`]. Standard library imports
/// prefer a uniquely identified repository copy over the bundled sources, which
/// supply declarations without producing documents.
#[derive(Debug, Clone, Copy, Default)]
pub struct Goose;

impl Language for Goose {
    const NAME: &'static str = "goose";
    const VERSION: u64 = 42;

    type Facts = Facts;
    type Project = Project;
    type Question = Question;
    type Answer<'p> = Answer<'p>;

    fn role(&self, path: &str) -> Option<Role> {
        path.ends_with(".goose").then_some(Role::Source)
    }

    fn library(&self) -> &[(&str, &str)] {
        library::FILES
    }

    fn can_guess(&self, _guess: &Guess<'_>) -> bool {
        true
    }

    fn is_sure_of_outside(&self, _written: &str) -> bool {
        true
    }

    fn declare(&self, _: &str, text: &str, budget: &Budget) -> Option<Facts> {
        facts::declare(text, budget)
    }

    fn project(
        &self,
        sources: Vec<Source<Facts>>,
        symbols: &mut Symbols,
        budget: &Budget,
    ) -> Project {
        Project::new(&sources, library::FILES.len(), symbols, budget)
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
        resolve::resolve(path, text, view, out);
    }
}
