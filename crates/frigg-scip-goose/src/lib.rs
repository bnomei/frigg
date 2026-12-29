//! Finds what the names in Goose code refer to.
//!
//! Goose has no build that lists its files and no interface files. An import loads a file, and
//! everything that a program loads is visible everywhere in it. So the files of a repository are
//! first put together to [programs](programs), and a name is linked if all programs with its file
//! agree. Functions can be overloaded by the types of their parameters, and `x.f()` calls `f(x)`.
//! For both, and for fields, the types of values are followed through the code, as far as it says
//! them. What the code leaves out, such as the types in generic functions, stays unknown.
//!
//! The rules are those of the specification of Goose, mostly its sections 7.1, 7.5 and 11.1.
#![forbid(unsafe_code)]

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

/// The language, for [`frigg_scip::update`].
#[derive(Debug, Clone, Copy, Default)]
pub struct Goose;

impl Language for Goose {
    const NAME: &'static str = "goose";
    const VERSION: u64 = 2;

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

    /// In eight repositories 293 of 347 such places mean the symbol.
    fn can_guess(&self, _guess: &Guess<'_>) -> bool {
        true
    }

    /// In 20 repositories, `goose lsp` agrees at 5,006 of the 5,018 of these names that it knows and
    /// that something there has too. At the others it is wrong: it leads from the `clear` of a list to
    /// a function for a struct.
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
