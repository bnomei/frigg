//! Resolves Go names from repository sources, `go.mod`, `go.work` and bundled standard library
//! declarations. No Go toolchain, module cache or build step is required.
//!
//! # Build and package selection
//!
//! Each file selects at most one build. Default tags (cgo, Go experiments and release tags
//! through the version in `std/std.txt`) are tried across targets before any tag overrides.
//! Target order starts with `linux/amd64`, `darwin/arm64` and `windows/amd64`. Links omit
//! the build, so a portable file normally links to the Linux variant. When a package name
//! or receiver method has declarations in different builds, non-default variants carry a
//! zero-width open marker at the start of the name: shared references can be missing.
//!
//! Only a unique declaration in the selected build resolves. Without a known build, a lone
//! candidate must share the file's constraint or match the default build. Multiple candidates
//! require readable constraints and a unique unconditional or identically constrained match.
//!
//! Files starting with `_` or `.` are ignored. Only `_test.go` files see test declarations
//! in their own package. An external test package `p_test` can also see exported test
//! declarations in `p` in the same directory. Implementation searches include test methods
//! and interfaces even for non-test files.
//!
//! Standard library imports prefer the repository's own `std` module over bundled declarations.
//! Other imports prefer the importing module, workspace modules, local replacements (`go.work`
//! before `go.mod`), the nearest `vendor` copy, then a matching repository module. Conflicting
//! workspace replacements, ambiguous packages and unknown module paths leave imports open
//! (unlinked). Outside a module, a path suffix match alone cannot identify a local package.
//!
//! # Type inference
//!
//! Selectors follow the receiver's static type, not the concrete values assigned to an
//! interface. Calls use the declared results, substituting explicit and inferred type
//! arguments. An external call that takes a project type may return it, so the result
//! cannot be assumed external.
//!
//! # Ambiguity and incomplete source
//!
//! Duplicate declarations in one block or build, import/package or field/method collisions
//! and conflicting type arguments leave dependent names open. Equally near embedded members
//! conflict. An unknown external embedding at the same or shallower depth can hide an exported
//! member, but not a direct declaration or an unexported name. On an unknown receiver, a selector
//! stays open if the project declares a matching field or method; otherwise it counts as external.
//!
//! Skipped text can shadow later uses or change their scope. Missing braces, `case` or `if`
//! can invalidate bindings; malformed signatures can obscure parameters or whole declarations.
//! Unclosed delimiters can change a receiver (`f(a.b` versus `f(a).b`) or assignment type.
//! Incomplete structs and interfaces retain only direct members; incomplete interfaces have
//! no known implementations. Top-level errors or conflicting package names can also obscure
//! promoted members and dot imports.
//!
//! A listed but unreadable file may declare any name in its directory. Unresolved package
//! names, dot imports and promoted members stay open; predeclared names retain their meaning.
//! An unreadable package blocks `vendor` fallback and an unreadable `go.mod` leaves potential
//! imports open. Omitted files provide no such protection: missing generated declarations can
//! appear external or allow a different declaration to resolve.
//!
//! # Limits
//!
//! Files count as unreadable above 1,000,000 tokens or 100,000 nonlocal names. The
//! [`frigg_scip`] work budget allows 2,000 such names plus one per ten bytes, up to that cap.
//! Further limits can leave names open:
//!
//! - 150 nesting levels, 1,000 bytes per module or import path, 4,096 bytes per build constraint.
//! - 200 embedded types across at most 50 levels, 100 type parameters and 20 inference rounds.
//! - 50,000 steps per build-specific lookup and 500 tokens per shared declaration for inference.
//!
//! Implementation searches reserve budget for other work and cap results at 200 interfaces
//! per concrete type and 1,000 links per method. Truncation marks the file unfinished. Results
//! exclude interfaces unavailable in the type's build and implementations that rely on unknown
//! external methods. Coverage for an interface and its matching methods is incomplete when an
//! unknown signature component prevents proof, or when a project method matches and a missing
//! embedding could supply the remaining exported methods. Concrete types use the method
//! set of `*T`, so a link does not imply that `T` alone implements the interface. Interfaces
//! list only their embedded interfaces.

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

const MAX_TOKENS: usize = 1_000_000;
const MAX_NAMES: u32 = 100_000;

/// A two-byte declaration can retain up to a kilobyte of project data.
const NAME_WORK: usize = 1_000;

/// Go source and manifest adapter for [`frigg_scip::update`].
#[derive(Debug, Clone, Copy)]
pub struct Go;

/// Go declarations from `std/generate.go` under `std/LICENSE`: release line, then `//path` blocks.
const STANDARD_LIBRARY: &str = include_str!("../std/std.txt");

/// Highest supported `go1.N` build tag, as a minor version.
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
    const VERSION: u64 = 8;

    type Facts = Facts;
    type Project = Project;
    type Question = Question;
    type Answer<'p> = Answer<'p>;

    fn role(&self, path: &str) -> Option<Role> {
        match path.rsplit('/').next()? {
            "go.mod" | "go.work" => Some(Role::Manifest),
            name if name.starts_with(['_', '.']) => None,
            name => name.ends_with(".go").then_some(Role::Source),
        }
    }

    fn library(&self) -> &[(&str, &str)] {
        &LIBRARY
    }

    /// External-name calibration: scip-go agreed on all 3,111 overlapping names checked in frp.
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
