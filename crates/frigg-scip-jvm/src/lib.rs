//! Finds what the names in the Java and Kotlin files of a repository refer to.
//!
//! Both languages are read into one form, because their classes use each other. What the files of a
//! repository do not declare is outside of it: classes of libraries are not looked for, except for
//! the most used ones of Java and Kotlin, which this crate describes so that types can be followed
//! through them.
//!
//! A run has these steps:
//!
//! 1. `java` and `kotlin` read files into an `ast`, whose facts are what other files can see.
//! 2. `project` gives everything a key, and `build` finds out the types of all declarations.
//! 3. `resolve` goes through a file. `code` follows statements and types, `names` finds what a name
//!    means, and `calls` picks one of several functions.
//!
//! `view` answers what names and types mean in one file. Steps 2 and 3 use it in the same way, but
//! only in the last one are the questions written down.

mod ast;
mod build;
mod builder;
mod calls;
mod code;
mod java;
mod kotlin;
mod lexer;
mod library;
mod names;
mod project;
mod references;
mod repair;
mod resolve;
mod types;
mod view;

use std::borrow::Cow;

use frigg_scip::{Budget, Guess, Language, Role, Source, Symbols, View, Writer};

/// Java and Kotlin.
#[derive(Debug, Clone, Copy, Default)]
pub struct Jvm;

/// Reads a file. `None` says that it is not known what the file declares: names around code that is
/// left out could mean something else than they seem to.
fn read(path: &str, text: &str, budget: &Budget) -> Option<ast::Ast> {
    // Text in quotes can have zeros, which end a file for the parsers.
    let text = match text.contains('\0') {
        true => Cow::Owned(text.replace('\0', " ")),
        false => Cow::Borrowed(text),
    };
    let text = &*text;
    let ast = match path.ends_with(".java") {
        true => java::read(text, budget),
        false => kotlin::read(text, path.rsplit('/').next().unwrap_or(path), budget),
    };
    (!ast.is_cut).then_some(ast)
}

impl Language for Jvm {
    const NAME: &'static str = "jvm";
    const VERSION: u64 = 1;

    type Facts = ast::Facts;
    type Project = project::Project;
    type Question = project::Question;
    type Answer<'p> = project::Answer<'p>;

    fn role(&self, path: &str) -> Option<Role> {
        let is_code = [".java", ".kt", ".kts"]
            .iter()
            .any(|end| path.ends_with(end));
        // It has no names of classes that anybody declares.
        let is_module = path.ends_with("module-info.java");
        (is_code && !is_module).then_some(Role::Source)
    }

    fn library(&self) -> &[(&str, &str)] {
        library::FILES
    }

    fn can_guess(&self, guess: &Guess<'_>) -> bool {
        // The names that builders and assertions have in many libraries.
        !["assertThat", "build"].contains(&guess.name) && !library::has(guess.name)
    }

    fn declare(&self, path: &str, text: &str, budget: &Budget) -> Option<ast::Facts> {
        let Some(ast) = read(path, text, budget) else {
            return Some(lexer::gap(path, text));
        };
        let mut facts = ast.facts;
        let mut classes = facts.classes.iter();
        if classes.any(|class| class.flags.has(ast::Flags::BROKEN)) {
            facts.words = lexer::names(path, text);
        }
        Some(facts)
    }

    fn project(
        &self,
        mut sources: Vec<Source<ast::Facts>>,
        symbols: &mut Symbols,
        budget: &Budget,
    ) -> project::Project {
        for source in &mut sources {
            source.facts.take_if(|facts| !facts.is_sound());
        }
        let library = library::FILES.len();
        let project = project::Project::new(&sources, library, symbols, budget);
        build::Build::new(&project, &sources, budget).all();
        project
    }

    fn answer<'p>(
        &self,
        project: &'p project::Project,
        question: &project::Question,
        budget: &Budget,
    ) -> Option<project::Answer<'p>> {
        // Every file remembers what it asked, which takes a few hundred bytes.
        let _ = budget.spend(250);
        project.answer(question, budget)
    }

    fn resolve(&self, path: &str, text: &str, view: &View<'_, Self>, out: &mut Writer<'_, Self>) {
        resolve::resolve(path, text, view, out);
    }
}
