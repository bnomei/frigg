//! Resolves Go names from repository sources, `go.mod`, `go.work` and bundled standard library
//! declarations. No Go toolchain, module cache or build step is required.
//!
//! # Build selection
//!
//! Each file uses one build. The resolver tries default tags on each target, starting with
//! `linux/amd64`, `darwin/arm64` and `windows/amd64`, then searches for tag overrides. Defaults
//! include cgo, Go experiments and release tags through the version in `std/std.txt`.
//! **Links do not record the build.** A portable file normally links to the Linux variant.
//!
//! Only a unique declaration in the selected build resolves. Declarations exclusive to other
//! builds leave the name open (unlinked). If no build matches, a single candidate must share the
//! file's constraint or match the default build. Among multiple candidates only an unconditional
//! or identically constrained declaration can match, and both constraints must be readable.
//!
//! Go ignores filenames starting with `_` or `.`. Only tests see test declarations in their
//! package, but implementation searches include test methods and interfaces.
//!
//! # Imports
//!
//! Lookup prefers the importing module, then workspace modules, local replacements (`go.work`
//! before `go.mod`), the nearest `vendor` copy and finally a matching repository module. This
//! favors editable source over vendored or released versions. Workspace modules share replacements;
//! conflicting replacements leave imports open. So do ambiguous package directories, unresolved
//! module paths and multiple directory matches outside a module.
//!
//! Unknown external types expose no declarations. A selector on an unknown receiver stays open
//! only if the project declares a field or method of that name. Otherwise it counts as external.
//!
//! # Ambiguity and incomplete source
//!
//! Duplicate declarations in one block or build, import/package and field/method collisions,
//! and conflicting type arguments leave dependent names open. Equally near embedded members
//! conflict. An unknown external embedding at the same or shallower depth can also hide an
//! exported member, but not a direct declaration or an unexported name.
//!
//! The parser tracks skipped text and possible declarations to avoid false fallback links:
//!
//! - Incomplete structs and interfaces retain direct members only. Incomplete interfaces have
//!   no known implementations. Top-level errors or conflicting package names also make promoted
//!   members and dot imports uncertain.
//! - Missing braces invalidate function scopes. Malformed signatures leave possible parameters
//!   open in the body, or all names for a function literal. Invalid receivers or type parameter
//!   lists can invalidate the entire declaration.
//! - Unclosed delimiters can change a selector's receiver (`f(a.b` versus `f(a).b`) or the type
//!   of an assignment target. Trailing fragments can invalidate a type or variable's members.
//! - A bare function or type name, or a variable without type or value, need not be a complete
//!   declaration. A partial statement can shadow later uses in its block. Missing `case` or `if`
//!   can change the scope of preceding declarations. Only names present in the text are affected.
//!
//! A listed but unreadable file may declare any name in its directory. Unresolved package names,
//! dot imports and promoted members stay open; predeclared names retain their meaning. A directory
//! with no readable files blocks fallback to `vendor`. An unreadable `go.mod` leaves potential
//! imports of that module open. **Omitted files provide no such protection.** Missing generated
//! declarations can appear external or allow a different declaration to resolve.
//!
//! # Limits
//!
//! In addition to the [`frigg_scip`] work budget, files exceeding 1,000,000 tokens or 2,000
//! nonlocal names plus one per ten bytes (maximum 100,000) count as unreadable. Further limits
//! leave dependent names open:
//!
//! - 150 nesting levels, 1,000 bytes per module or import path, 4,096 bytes per build constraint.
//! - 200 embedded types across at most 50 levels, 100 type parameters and 20 inference rounds.
//! - 50,000 steps per build-specific lookup and 500 tokens per shared declaration for inference.
//!
//! Implementation searches reserve part of the budget for other work and apply the same limits
//! to embedding types. Truncation can omit links and marks the file unfinished. The caps are
//! 200 interfaces per type and 1,000 per method. Results exclude interfaces unavailable in the
//! type's build and implementations that rely on unknown external methods. Interfaces list only
//! their embedded interfaces, not every structurally compatible interface.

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
    const VERSION: u64 = 3;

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
