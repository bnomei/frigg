//! Resolves Java and Kotlin references against a shared project index.
//!
//! `java` and `kotlin` lower both languages to the same `ast`. `project` assigns declaration keys
//! and `build` resolves their types. `resolve` then follows statements and types (`code`), looks
//! up names (`names`) and selects overloads (`calls`). Both passes use the same file `view`, but
//! only `resolve` records queries for incremental updates.
//!
//! # Visibility
//!
//! File paths determine visibility without Gradle or Maven metadata:
//!
//! - `src/test` is hidden from `src/main` and other modules.
//! - Platform declarations are hidden from common code and other platforms. Recognized layouts
//!   include `jvmMain/kotlin`, `common/src` and `jvm/test`.
//! - Modules can reference one another. For duplicate fully qualified class names, the nearest
//!   module wins. Ties stay open.
//! - `testData`, resources under `src` and templates with packages like `${package}` have
//!   separate visibility from ordinary sources.
//!
//! # Open and outside names
//!
//! Open names have no definite target. Sources of ambiguity include:
//!
//! - Overloads distinguished by an unknown external type, lambda result or overloaded callable
//!   reference. Kotlin lambda arity can still select an overload. `suspend` is not part of a type
//!   here, so it cannot distinguish overloads.
//! - `f(List<A>)` versus `f(Object)` for a `List<B>`: context may still affect type arguments.
//! - Missing supertypes can hide inherited members but not declarations on the class itself.
//!   A JDK superclass method takes precedence over an interface redeclaration such as `size()`;
//!   if the superclass might declare it, the link stays open.
//! - Possible generated declarations. Lombok contributes names, not types, and excludes names
//!   copied by `@Delegate` or chosen by `lombok.config`.
//! - Possible Scala and Groovy declarations, identified by name only.
//! - Unparseable text and the package names or class members it could declare. A listed file with
//!   no readable text may declare any name in the packages implied by its directories. A Unicode
//!   escape such as `\u0061` in a Java identifier affects the entire file.
//! - Values after calls to project functions with `implies` contracts.
//!
//! Library and language-provided names, including implicit enum `values()`, count as outside.
//! Only bundled library signatures participate in type propagation. An unimported project class
//! or function can keep a name open. Project packages, labels, `it` and `field` are omitted.
//!
//! # Limits
//!
//! In addition to the work and memory budgets of [`frigg_scip`], resolution leaves names open
//! beyond these limits:
//!
//! - 400 functions with one name in a class or package, or 2,000 in the packages with one name of
//!   all modules together.
//! - 200 classes above one, 255 parameters, 64 type parameters, and 64 names in a path.
//! - 120 parts in a type, 40 types inside each other in Kotlin, and 400 tokens in something that
//!   only may be a type, as in `a < b`.
//! - 512 KB for a Java file with valid syntax that its grammar does not know. In a longer one, the
//!   names around it are open.
//! - 200 letters in the name of a class with a builder of Lombok, or in the prefix of its methods.
//! - Frigg does not read files with more than 2 MB. It only lists them, so they count as files that
//!   cannot be read.
//!
//! Frigg does not begin a run at all if [`peak_memory`](Language::peak_memory) is too high.
//!
//! # Known gaps
//!
//! Valid code can produce incorrect links or outside classifications in these cases:
//!
//! - In `library { name }`, an unknown lambda receiver may shadow an enclosing property. Without
//!   project arguments, resolution can still link `name` to the enclosing property.
//! - Bundled signatures target JDK 21, Kotlin 2.4 and coroutines 1.9, not later additions.
//! - After `e = Own()` in a `try` or a loop, a Kotlin variable `e` with the type of a library, such
//!   as `Exception`, counts as one of that type again. Then `e.own()` is marked as from outside. A
//!   variable with the type `Any` or a class of the project leaves it open.
//! - Java calls can link to Kotlin `@JvmSynthetic` functions despite their invisibility to Java.
//! - A Kotlin property `size` does not count as an implementation of the method `size()` that an
//!   interface in Java declares again.
//! - If both branches of an `if` assign a `Box` to a Kotlin variable `s: Shape`, `s.name()` leads to
//!   the one of `Shape` instead of that of `Box`. It is the other way around in a local function or
//!   an object, if the variable is assigned again behind it.
//! - Kotlin can infer the type of an argument from the overload it is testing. For `f(id(1))` it
//!   can choose `f(Byte)` where this crate takes `f(Number)`. It can also prefer a function that
//!   takes the result of `A::property` over one that ignores it.
//! - `import lib.*` may introduce a better overload than the linked project function.
//!
//! These need code that does not compile, or files that cannot be read:
//!
//! - `Buf.In` is from outside if `Buf` is a class of the project that the file does not import.
//! - In a class with a mistake in it, the name of a nested class can lead to one with the same name
//!   that the class inherits.
//! - If no file of a module can be read, and its directories do not name the whole package, its
//!   names are from outside in other modules.
//! - A syntax error in one file can redirect a call in another file to the wrong overload.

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

/// Joint Java and Kotlin resolver.
#[derive(Debug, Clone, Copy, Default)]
pub struct Jvm;

fn is_code(path: &str) -> bool {
    let mut ends = [".java", ".kt", ".kts"].iter();
    ends.any(|end| path.ends_with(end))
}

/// Returns `None` if omitted declarations could change name resolution throughout the file.
fn read(path: &str, text: &str, budget: &Budget) -> Option<ast::Ast> {
    // Parsers treat NUL as EOF even inside string literals.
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
        // Module descriptors do not declare classes.
        if path.ends_with("module-info.java") {
            return None;
        }
        let is_other = [".scala", ".groovy"].iter().any(|end| path.ends_with(end));
        match is_code(path) {
            true => Some(Role::Source),
            false => is_other.then_some(Role::Manifest),
        }
    }

    fn library(&self) -> &[(&str, &str)] {
        library::FILES
    }

    fn can_guess(&self, guess: &Guess<'_>) -> bool {
        // Common assertion and builder names are poor evidence of a project reference.
        !["assertThat", "build"].contains(&guess.name) && !library::has(guess.name)
    }

    fn is_sure_of_outside(&self, _written: &str) -> bool {
        true
    }

    /// File count and size approximate declaration volume before parsing.
    fn peak_memory(&self, sizes: impl Iterator<Item = u64>) -> u64 {
        let (files, bytes) = sizes.fold((0, 0), |(files, bytes), size| (files + 1, bytes + size));
        (20 << 20) + files * (20 << 10) + bytes * 2
    }

    fn declare(&self, path: &str, text: &str, budget: &Budget) -> Option<ast::Facts> {
        let Some(ast) = is_code(path).then(|| read(path, text, budget)).flatten() else {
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
        // Charge for retaining the question in the file's incremental state.
        let _ = budget.spend(50);
        project.answer(question, budget)
    }

    fn resolve(&self, path: &str, text: &str, view: &View<'_, Self>, out: &mut Writer<'_, Self>) {
        resolve::resolve(path, text, view, out);
    }
}
