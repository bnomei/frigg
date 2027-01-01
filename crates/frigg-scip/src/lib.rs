//! Incremental SCIP indexing from repository text and bundled declarations.
//! Builders must not run project code, build the project, or read external files.
//!
//! [`update`] builds a shared project from per-file facts, resolves files in parallel
//! and passes each [`Document`] to the caller's encoder. `frigg-scip-codec` provides
//! the SCIP wire format.
//!
//! # Resolver contracts
//!
//! Report every reference. Link certain targets with [`Writer::refer`], mark uncertain ones
//! with [`Writer::open`], and use [`Writer::outside`] only when no project declaration can match.
//! For known external packages, [`Writer::outside_in`] and [`Symbols::outside_package`] let
//! Frigg group uses.
//!
//! In [`Language::resolve`], access other files only through [`View`]. Even misses are
//! dependencies: a changed answer or rounded lookup cost invalidates every document
//! that requested it. Keep answers narrow and deterministic. Prefer [`Key`] and [`Name`]
//! to positions or list indices, and never depend on hash map iteration order.
//!
//! Keep positions out of facts so moving code does not invalidate other files. Facts must
//! own their children: indices into untrusted saved state could introduce cycles.
//!
//! Charge input-dependent work to [`Budget`], including candidate scans and recursion.
//! On exhaustion, stop lookups. The fallback depends on the phase:
//!
//! - `declare`: [`Source::facts`] becomes `None`.
//! - `project`: all references stay open.
//! - `resolve` and `answer`: subsequent references stay open. Continue scanning the file to
//!   report them. Files share a limited pool of steps beyond their individual allowances.
//!
//! The recursion limit in [`Budget::deeper`] does not exhaust the budget. Leave dependent
//! references open and scan the skipped subtree without recursion. Separate size limits apply
//! to names, symbols, facts, answers and documents.
//!
//! See [`check`] for shared contract tests and `tests/toy/language.rs` for a sample builder.

mod asked;
mod budget;
pub mod check;
mod document;
mod state;
mod stored;
mod symbols;
mod view;

use std::borrow::Cow;
use std::hash::Hash;

pub use budget::Budget;
pub use document::{
    Declaration, Definition, Document, Guess, IMPLICIT_BLOCK_PARAMETER, IMPLICIT_CALL_SUFFIX,
    Occurrence, Place, SymbolKind, Target, Writer,
};
pub use state::{File, Summary, update, version};
pub use stored::{In, Mixer, Name, Out, Stored, Written};
pub use symbols::{
    Key, OPEN_PREFIX, OUTSIDE_PREFIX, SYMBOL_PREFIX, Suffix, Symbols, escape_symbol,
    open_candidate_symbol, open_implementation_symbol, open_symbol, outside_symbol,
};
pub use view::View;

/// Indexing rules for one language or a group that shares a project.
pub trait Language: Sync + Sized {
    /// Language identifier in SCIP symbols, such as `go`.
    const NAME: &'static str;
    /// Bump when resolution semantics or stored types change. The index also tracks
    /// the `frigg-scip` crate version and bundled library contents.
    const VERSION: u64;

    /// Position-independent file declarations, defined with [`stored!`].
    type Facts: Stored + Send;
    /// Shared lookup data built from all declarations.
    type Project: Sync;
    /// Persisted lookup request. Use [`stored!`] with stable [`Name`] and [`Key`] values.
    /// Equality must agree with the encoded bytes: files cache by value, workers share
    /// fingerprints by encoding.
    type Question: Stored + Clone + Eq + Hash + Send + Sync;
    /// Complete lookup result. Use [`written!`] and borrow project data for cheap clones.
    type Answer<'p>: Written + Clone;

    /// Classifies a repository path, returning `None` to skip it.
    fn role(&self, path: &str) -> Option<Role>;

    /// Bundled sources contribute declarations to every project but produce no documents.
    fn library(&self) -> &[(&str, &str)] {
        &[]
    }

    /// Normalizes equivalent spellings for open and unqualified outside symbols,
    /// e.g. by stripping Rust's `r#` prefix.
    fn open_name<'n>(&self, written: &'n str) -> Cow<'n, str> {
        Cow::Borrowed(written)
    }

    /// Allows a related file's open reference to appear as a guess for the only project
    /// symbol of that name. Enable only after measuring precision for the language.
    fn can_guess(&self, _guess: &Guess<'_>) -> bool {
        false
    }

    /// Allows Frigg to treat [`Writer::outside`] as conclusive for this source spelling.
    /// Require fewer than one error per 200 cases in a sample of at least 200 outside
    /// references whose names also occur in project declarations.
    fn is_sure_of_outside(&self, _written: &str) -> bool {
        false
    }

    /// Estimates peak bytes for admission control. Consuming the iterator triggers file listing;
    /// the default skips both listing and estimation.
    fn peak_memory(&self, _sizes: impl Iterator<Item = u64>) -> u64 {
        0
    }

    /// Extracts position-independent declarations. `None` means unknown, not an
    /// empty file. An unchanged file can retain this result across runs.
    fn declare(&self, path: &str, text: &str, budget: &Budget) -> Option<Self::Facts>;

    /// Builds project symbols from bundled sources followed by repository sources
    /// and manifests in path order. Identical paths and facts must yield identical
    /// lookups: [`update`] can reuse answer fingerprints without calling [`Self::answer`].
    fn project(
        &self,
        sources: Vec<Source<Self::Facts>>,
        symbols: &mut Symbols,
        budget: &Budget,
    ) -> Self::Project;

    /// Answers one dependency lookup. Return `None` for a miss; distinguish an unknown
    /// scope from a miss if it could shadow another match. The result and step cost
    /// must be independent of query order. Precompute shared work in [`Self::project`].
    fn answer<'p>(
        &self,
        project: &'p Self::Project,
        question: &Self::Question,
        budget: &Budget,
    ) -> Option<Self::Answer<'p>>;

    /// Emits definitions and references for one file using only its text, path and view.
    fn resolve(&self, path: &str, text: &str, view: &View<'_, Self>, out: &mut Writer<'_, Self>);
}

/// Determines whether a file contributes declarations, a document, or both.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// Contributes declarations and a document.
    Source,
    /// Project metadata such as `go.mod`, without a document.
    Manifest,
    /// Foreign code such as a Vue component using TypeScript declarations. Consumers skip
    /// declaration and project construction and have no file symbol. Mark possible uses
    /// as open so reference lists do not appear complete.
    Consumer,
}

/// Project input, including unreadable sources and manifests.
#[derive(Debug)]
pub struct Source<F> {
    pub path: String,
    /// `None` means unknown declarations. Leave references that depend on them open.
    pub facts: Option<F>,
}
