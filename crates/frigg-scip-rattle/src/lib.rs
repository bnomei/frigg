//! Source-only Rattle navigation uses the Rust-family resolver without Rust's
//! implicit crate dependencies. Contracts can read program parameters, but proof
//! applications are not program calls. Uncertain parameter reads stay open.

use std::borrow::Cow;

use frigg_scip::{Budget, Language, Role, Source, Symbols, View, Writer};
use frigg_scip_rust::{Answer, Dialect, Facts, Known, Question, Rust};

mod bazel;

/// Resolver for `.rt` sources. Neither Bazel nor the proof checker runs.
pub struct Rattle;

/// Returns the virtual manifest path for a repository-relative `.rt` symlink.
/// Use the link's path as `path` and its indexed target's path as the manifest text.
/// Retargeting then invalidates the project without emitting a second document.
/// The NUL prefix cannot collide with a real path.
pub fn source_link(path: &str) -> String {
    format!("\0{path}")
}

fn dialect() -> Dialect {
    Dialect {
        grammar: frigg_grammar_rattle::LANGUAGE.into(),
        extension: ".rt",
        max_item_expansions_per_file: 512,
    }
}

impl Language for Rattle {
    const NAME: &'static str = "rattle";
    // The shared resolver and the Rattle-specific workspace rules can change independently.
    const VERSION: u64 = (Rust::VERSION << 32) | 6;

    type Facts = Facts;
    type Project = Known;
    type Question = Question;
    type Answer<'p> = Answer<'p>;

    fn role(&self, path: &str) -> Option<Role> {
        if path.starts_with('\0') {
            return Some(Role::Manifest);
        }
        match path.rsplit('/').next()? {
            "BUILD.bazel" | "BUILD" | "MODULE.bazel" => Some(Role::Manifest),
            name if name.ends_with(".rt") => Some(Role::Source),
            _ => None,
        }
    }

    fn library(&self) -> &[(&str, &str)] {
        // Reserve the engine's three library roots without importing Rust's APIs.
        &[("std.rt", "pub mod core_crate {} pub mod alloc_crate {}")]
    }

    fn open_name<'n>(&self, written: &'n str) -> Cow<'n, str> {
        Rust.open_name(written)
    }

    fn declare(&self, path: &str, text: &str, _: &Budget) -> Option<Facts> {
        dialect().declare(self.role(path)?, text)
    }

    fn project(
        &self,
        sources: Vec<Source<Facts>>,
        symbols: &mut Symbols,
        budget: &Budget,
    ) -> Known {
        let workspace = bazel::workspace(&sources[1..]);
        dialect().project(sources, symbols, budget, Some(workspace))
    }

    fn answer<'p>(
        &self,
        known: &'p Known,
        question: &Question,
        budget: &Budget,
    ) -> Option<Answer<'p>> {
        Rust.answer(known, question, budget)
    }

    fn resolve(&self, path: &str, text: &str, view: &View<'_, Self>, out: &mut Writer<'_, Self>) {
        frigg_scip_rust::resolve(path, text, view, out);
    }
}
