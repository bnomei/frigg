//! Finds what the names in the Go files of a repository refer to.
//!
//! [`Go`] tells [`frigg_scip::update`] how Go works. It needs the source text, the `go.mod` files
//! and the `go.work` files, and nothing else: no Go toolchain, no module cache, and nothing that a
//! build would generate. What the standard library declares comes with this crate, in `std/std.txt`.
//!
//! It has a parser of its own instead of a grammar for Tree-sitter, because half-written code is
//! only safe to link if it is known which text could not be read, and what it could have declared.
//!
//! # Which files belong together
//!
//! A package can have other files for every system and every set of build tags, and a name can be
//! declared in several of them. So every file is looked at in one build: the first one that has the
//! file, from a list that begins with `linux/amd64`, then `darwin/arm64`, then `windows/amd64`. Cgo
//! is on, and tags such as `integration` are only set if the file needs them. Tags such as `go1.21`
//! are set up to the version of Go in `std/std.txt`. In that build,
//!
//! - a name leads to the declaration that the build has, so `open` in a file for every system leads
//!   to `open_linux.go`, and in `file_windows.go` to `open_windows.go`,
//! - a name with several declarations in the build stays open,
//! - a name that only other builds declare stays open, even if there is only one declaration. So
//!   `openRegistry` in a file for every system does not lead to `registry_windows.go`.
//!
//! No build has a file that needs a newer version of Go, or one with a constraint that nothing
//! fulfils. A name in it leads to the only declaration if Linux has that, and to one of several if
//! it is always there together with the file.
//!
//! **So a link from a file for every system shows what the name means on Linux.** On Windows it can
//! be another declaration, and nothing says so at the link.
//!
//! Tests see what the tests of their own package declare, and other files do not. But what a type
//! implements includes the interfaces and methods in tests, wherever they are. Files with names that
//! start with `_` or `.` are left out, as Go does.
//!
//! # Where an import leads
//!
//! The repository can have several modules. An import leads to the first of these that is there:
//!
//! 1. the module of the file,
//! 2. another module of the same workspace,
//! 3. the directory of a `replace` in the `go.work` file, and then in the `go.mod` file. In a
//!    workspace, that is the one of any of its modules, and the import stays open if they differ,
//! 4. the closest `vendor` directory,
//! 5. another module of the repository with this path, although a build would download a released
//!    version of it.
//!
//! So a `replace` with a directory wins over the copy in `vendor`, because that is the code that
//! people edit. What is from outside of the repository is marked so. Its types are not known, so a
//! field or method behind one is only open if something in the repository has a field or method with
//! that name.
//!
//! # What stays open
//!
//! A name that could mean several things has no link, and it is marked as open:
//!
//! - A name that one build declares twice, also as an import and in the package, as a field and a
//!   method, or in the same block.
//! - A field or method that a type gets from two embedded types at the same distance, or that a
//!   type from outside could have, too, at the same or a shorter distance. Go does not compile a
//!   use of a name that two have at the same distance, but the code can be unfinished. What a type
//!   declares itself stays certain, and so do names that are not exported.
//! - An import of a directory with several packages, and one that the manifests lead to several
//!   places. The same is true for every import from outside of a module whose `go.mod` cannot be
//!   read, and for an import by a file without a module that several directories could be.
//! - A type parameter for which the arguments have different types.
//! - What is declared for a build constraint that cannot be read, next to others.
//!
//! # Code that somebody is writing
//!
//! What is missing in a file must not lead to something else that has the name, too. So these stay
//! open, along with all names in text that cannot be read:
//!
//! - Every field and method of a struct or interface that is not finished, except for those that it
//!   already has itself. Nothing implements such an interface.
//! - If there is a mistake in a file outside of functions, or files in a directory do not agree on
//!   the name of the package: what the package would get from somewhere else. That is a field or
//!   method of an embedded type, and a name of `import .`.
//! - All names in a function in which a brace is missing. In the same way, a type or variable has no
//!   known fields and methods if the text after it can still belong to it.
//! - The names that a signature with a mistake mentions, in the body of the function. For a function
//!   literal, these are all names in the body.
//! - A field or method inside of a bracket without an end, because `f(a.b` can become `f(a).b`, and
//!   for the same reason one of `v` after `v := f(a`.
//! - A function without `(` after its name, a type with nothing after it, and a variable without
//!   type and value. They declare nothing yet, because the name can be the start of another one.
//! - All names in a function or type with a mistake in the brackets of its receiver or its type
//!   parameters. It declares nothing either, because any of the names can be a type parameter.
//! - The name in a statement that can become a definition, as in `name` or `for name`, and the same
//!   name after it in the block.
//! - The names that a block declares before a clause without `case`, or in a line before something
//!   that cannot be read, as in `a := b; c {` without `if`.
//!
//! That needs the name in the text. After `const` or `x,` with nothing else in the line, another name
//! means what it would mean without the line.
//!
//! # Files that cannot be read
//!
//! Such a file can declare anything in its directory. So names stay open there as with a mistake
//! outside of functions, and also those that nothing else in the package declares. An import of a
//! directory in which no other file can be read stays open too, even if there is a copy in `vendor`.
//! Without a `go.mod` file, so does every import that could lead into its module. Names that Go
//! declares by itself, such as `error`, keep their meaning.
//!
//! That is only so for files that are in the list, such as those that are too large. **If a file is left
//! out of it, nobody knows that something is missing.** What it declares counts as something from outside
//! then, or a name leads to what it would mean without the file, such as the method of an embedded type.
//!
//! # Limits
//!
//! Every file has a budget of steps for its size, as [`frigg_scip`] describes. Beyond these limits,
//! names are open:
//!
//! - A file can have 1,000,000 tokens. Outside of functions, it can declare 2,000 names and one more
//!   for every ten bytes, but not more than 100,000. Otherwise it is a file that cannot be read.
//! - Code can be nested 150 levels deep. Paths of modules and imports can have 1,000 bytes, and a
//!   build constraint can have 4,096.
//! - A field or method can come from one of 200 embedded types, up to 50 levels away.
//! - A type or function can have 100 type parameters, and what they are has to be settled after 20
//!   rounds through the constraints.
//! - It can take 50,000 steps to choose the declaration of a name that a build has.
//! - If a declaration outside of functions has more than 500 tokens, several names in it cannot get
//!   their types from it.
//!
//! To find out what the methods of a file are for, it also has to look at the types that embed its
//! own. It can spend only a part of its budget on that, and the limits for embedded types are the
//! same. A type is listed for up to 200 interfaces, and a method for up to 1,000. If that is not
//! enough, links to interfaces are missing, and the file counts as unfinished.
//!
//! # What is missing or can be wrong
//!
//! - A type that embeds one from outside, as in `struct{ *quic.Conn }`, is not listed for the
//!   interfaces that it implements only with the methods of that.
//! - A type is only listed for interfaces that its own build has. So a type in a file for every system
//!   says nothing about an interface that only Windows has.
//! - An interface lists the interfaces that it embeds, and not others that it has the methods of.
//! - A link can lead to the variant of a name for builds with cgo, or with the experiments that Go
//!   1.27 turns on by itself. These are links between systems, as above.
//! - What only generated files declare is marked as something from outside if they are not in the
//!   repository.

use std::sync::LazyLock;

use frigg_scip::{Budget, Language, Role, Source, Symbols, Writer};

use crate::project::{Answer, Facts, Project, Question};

mod ast;
mod constraint;
mod document;
mod infer;
mod lexer;
mod members;
mod modules;
mod names;
mod parser;
mod project;
mod resolver;
mod scope;
mod stmts;
mod types;
mod values;

/// Larger files are not read. In real ones of 2 MiB there are up to 450,000 tokens and 17,000 names.
const MAX_TOKENS: usize = 1_000_000;
const MAX_NAMES: u32 = 100_000;

/// How much a name counts that others can use. All that is kept for it takes up to a kilobyte, and
/// it can be two bytes of text. Real files have ten bytes or more for each one.
const NAME_WORK: usize = 1_000;

/// The language Go, for [`frigg_scip::update`].
#[derive(Debug, Clone, Copy)]
pub struct Go;

/// What the standard library declares, after a line with the version of Go that it is from. Each
/// package comes after a line with its path. `std/generate.go` writes it, and `std/LICENSE` is the
/// licence of Go.
const STANDARD_LIBRARY: &str = include_str!("../std/std.txt");

/// The `27` of Go 1.27. Newer versions are not known, so nothing is built for them.
static RELEASE: LazyLock<u32> = LazyLock::new(|| {
    let line = STANDARD_LIBRARY.lines().next();
    let release = line.and_then(|line| line.strip_prefix("go1.")?.parse().ok());
    release.expect("the first line says it")
});

static LIBRARY: LazyLock<Vec<(&'static str, &'static str)>> = LazyLock::new(|| {
    let packages = STANDARD_LIBRARY.split("\n//");
    packages
        .filter_map(|package| package.split_once('\n'))
        .collect()
});

impl Language for Go {
    const NAME: &'static str = "go";
    const VERSION: u64 = 3;

    type Facts = Facts;
    type Project = Project;
    type Question = Question;
    type Answer<'p> = Answer<'p>;

    fn role(&self, path: &str) -> Option<Role> {
        match path.rsplit('/').next()? {
            "go.mod" | "go.work" => Some(Role::Manifest),
            // Go leaves these out.
            name if name.starts_with(['_', '.']) => None,
            name => name.ends_with(".go").then_some(Role::Source),
        }
    }

    fn library(&self) -> &[(&str, &str)] {
        &LIBRARY
    }

    /// scip-go agrees at all 3,111 of these names in frp that it knows and that something there has
    /// too.
    fn is_sure_of_outside(&self, _written: &str) -> bool {
        true
    }

    fn declare(&self, path: &str, text: &str, budget: &Budget) -> Option<Facts> {
        if self.role(path) == Some(Role::Manifest) {
            let manifest = modules::manifest(path, text, |steps| budget.spend(steps));
            return Some(Facts::Manifest(manifest));
        }
        let tokens = lexer::tokens(text).filter(|tokens| tokens.len() <= MAX_TOKENS)?;
        let file = parser::parse(text, &tokens, true);
        let is_small = file.names <= MAX_NAMES && budget.spend(NAME_WORK * file.names as usize);
        is_small.then_some(Facts::File(file))
    }

    fn project(
        &self,
        sources: Vec<Source<Facts>>,
        symbols: &mut Symbols,
        budget: &Budget,
    ) -> Project {
        Project::new(sources, LIBRARY.len(), symbols, budget)
    }

    fn answer<'p>(
        &self,
        project: &'p Project,
        question: &Question,
        budget: &Budget,
    ) -> Option<Answer<'p>> {
        project.answer(question, budget)
    }

    fn resolve(
        &self,
        path: &str,
        text: &str,
        view: &frigg_scip::View<'_, Self>,
        out: &mut Writer<'_, Self>,
    ) {
        if let Some(tokens) = lexer::tokens(text) {
            document::write(path, text, &tokens, view, out);
        }
    }
}
