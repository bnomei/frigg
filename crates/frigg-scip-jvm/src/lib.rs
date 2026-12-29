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
//!
//! # What code can see
//!
//! Nobody reads the files of Gradle or Maven, so the paths of the files say what belongs together.
//!
//! - Code in `src/main` does not see `src/test`, and no other module sees its tests.
//! - Common code does not see what a platform declares, and one platform does not see another one.
//!   Source sets can be called `jvmMain/kotlin`, or `common/src` and `jvm/test` as in Ktor.
//! - Any module can use any other one. If several have a class with the same full name, the nearest
//!   one is meant, and if two are as near, the name stays open.
//! - What is in `testData`, or in `resources` below `src`, exists only for the files that are there,
//!   too. The same is true for a template whose package is something like `${package}`.
//!
//! # What stays open
//!
//! A name that could mean several things has no link, and it is marked as open:
//!
//! - A function for which it depends on something unknown which one is called: a type from outside,
//!   what a lambda returns, or a reference to one of several functions. In Kotlin, most lambdas
//!   choose their function by the number of parameters, and those cases are certain.
//! - A member that nobody declares, if a class above is not in the repository. What the class
//!   itself declares stays certain.
//! - A method that an interface of the project declares again, as `size()` of a collection, if an
//!   abstract class of the JDK above could have it. If that class surely has it, it is meant.
//! - What Lombok or a generator for a package of the project can declare. Lombok's names are known,
//!   but not their types. Missing are the members of its builders, those that `@Delegate` copies,
//!   and a class `Fields` that somebody writes himself.
//! - All names in text that cannot be read, and those that such text could declare elsewhere: names
//!   in its package, and members of a class with a mistake in it. A file that is listed but cannot
//!   be read at all could declare anything in the packages that its directories stand for.
//! - All names in a Java file with an escape such as `\u0061` in one of its names.
//! - A value after a call of a function of the project whose contract has `implies`.
//! - Two functions that only differ in `suspend`, which is not a part of a type here.
//! - `f(List<A>)` and `f(Object)` for a `List<B>`. Only the first one could be ruled out, but the
//!   type arguments of a value can still be decided by the code around it.
//!
//! # What is from outside
//!
//! A name is marked so if a library or the language declares it, also where nobody declares it at
//! all, as in `values()` of an enum. Some names are not mentioned: packages of the project, labels,
//! `it` and `field`. If the project declares a class or function with that name, but the code does
//! not import it, the name stays open.
//!
//! # Limits
//!
//! Work and memory count towards the budgets of [`frigg_scip`]. Beyond these limits names stay open,
//! too, and none is reached by code that people write:
//!
//! - 400 functions with one name in a class or package, or 2,000 in the packages with one name of
//!   all modules together.
//! - 200 classes above one, 255 parameters, 64 type parameters, and 64 names in a path.
//! - 120 parts in a type, 40 types inside each other in Kotlin, and 400 tokens in something that
//!   only may be a type, as in `a < b`.
//! - 512 KB for a Java file with valid syntax that its grammar does not know. In a longer one, the
//!   names around it are open.
//! - Frigg does not read files with more than 2 MB. It only lists them, so they count as files that
//!   cannot be read.
//!
//! Frigg does not begin a run at all if [`peak_memory`](Language::peak_memory) is too high.
//!
//! # Known gaps
//!
//! These can lead to a wrong or missing link in valid code:
//!
//! - In `library { name }`, the receiver of the lambda could have a `name`, too, and nobody knows
//!   what the library does. If nothing of the project is passed to such a function, a property of
//!   the class around it is linked nevertheless.
//! - The libraries that this crate describes have one version: JDK 21, Kotlin 2.4 and coroutines
//!   1.9. Something that was added later is missing.
//! - After `e = Own()` in a `try` or a loop, a Kotlin variable `e` with the type of a library, such
//!   as `Exception`, counts as one of that type again. Then `e.own()` is marked as from outside. A
//!   variable with the type `Any` or a class of the project leaves it open.
//! - Java cannot call a Kotlin function with `@JvmSynthetic`, but this crate does not know that. If
//!   such a function has the same name as another one, a call in Java can lead to it.
//! - A Kotlin property `size` does not count as an implementation of the method `size()` that an
//!   interface in Java declares again.

mod ast;
mod build;
mod builder;
mod calls;
mod code;
mod java;
mod kotlin;
mod lexer;
mod library;
mod lombok;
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
        true if lexer::has_java_escapes(text) => return None,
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

    /// Counting only names that something in the project has too, the compilers agree about all
    /// 84,519 of them in five Java projects, and about 21,894 of 21,896 in seven of Kotlin.
    fn is_sure_of_outside(&self, _written: &str) -> bool {
        true
    }

    /// Fits 17 repositories with 271 to 184,799 files, for the larger one of a full run and one after
    /// an edit: the real peak is at most 36% above this and 24% below it. What counts is how much is
    /// declared, but nobody knows that before the files are read.
    fn peak_memory(&self, sizes: impl Iterator<Item = u64>) -> u64 {
        let (files, bytes) = sizes.fold((0, 0), |(files, bytes), size| (files + 1, bytes + size));
        (20 << 20) + files * (20 << 10) + bytes * 2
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
        let _ = budget.spend(50);
        project.answer(question, budget)
    }

    fn resolve(&self, path: &str, text: &str, view: &View<'_, Self>, out: &mut Writer<'_, Self>) {
        resolve::resolve(path, text, view, out);
    }
}
