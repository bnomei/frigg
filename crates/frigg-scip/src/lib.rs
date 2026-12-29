//! What Frigg's own SCIP builders for programming languages share.
//!
//! A builder finds what the names in the files of a repository refer to, from the text alone:
//! nothing is built, nothing of the project runs, and nothing outside of the repository is read.
//! It implements [`Language`], which says
//!
//! 1. what one file declares ([`declare`](Language::declare)),
//! 2. how the files fit together ([`project`](Language::project)), and what there is to know about
//!    that ([`answer`](Language::answer)),
//! 3. what the names in one file refer to ([`resolve`](Language::resolve)).
//!
//! [`update`] does the rest. It reads the files on several threads, hands over a [`Document`] for
//! each, and returns a state from which the next run continues. That run reads only the files that
//! changed, and resolves only those that changed or that got another answer.
//!
//! # What a language has to keep to
//!
//! *A name is linked only if it is certain.* A wrong link is worse than an open name, about which
//! Frigg tells the user. Say something about every name: [`Writer::refer`], [`Writer::open`], or
//! [`Writer::outside`] if the project cannot declare it. If it is also known which package does,
//! Frigg can list all uses of the same thing: see [`Writer::outside_in`] and
//! [`Symbols::outside_package`]. Then a name that could be a further use must not be left out.
//!
//! *Files learn about each other only from answers.* `resolve` gets the path and the text of its
//! file, and a [`View`] that it can ask questions. The view notes the questions, and compares all
//! that an answer contains with what it contained before. So nothing has to be said about what
//! depends on what, and nothing can be forgotten. It also means:
//!
//! - Do not get around the view, for example with something that a [`Language`] keeps for itself.
//! - Ask for as little as possible. A file is resolved again when any part of an answer changed,
//!   also a part that it did not look at.
//! - Leave places and numbers out of answers, such as lines or the position of a declaration in a
//!   list. They change with every edit. [`Key`] and [`Name`] do not.
//! - The same input has to lead to the same result. Do not go through a map in its order.
//!
//! *Facts say nothing about places.* When an edit only moves code, all facts stay the same, and
//! then no other file is looked at. `resolve` gets the text and can read the places from it.
//!
//! *Facts contain what belongs to them*, as in a tree. The state could be from anybody, and facts
//! that point to other facts by number could point to themselves.
//!
//! *Whatever the code decides the size of is counted* by a [`Budget`]: every loop over names,
//! members or candidates, and every function that calls itself. When a budget is spent, stop looking
//! things up and return anything:
//!
//! - The budget of `declare`: the facts of the file are not known ([`Source::facts`] is `None`).
//! - The budget of `project`: no name of any file is linked.
//! - The budget of `resolve`, which its answers count against too: every further name is open. Go
//!   through the rest of the file without asking, so that none is missing. All files together share
//!   what they take beyond 100 steps for each byte, and the last ones can find that nothing of it is
//!   left. Real projects do not come near that.
//!
//! Code that is nested too deep for [`Budget::deeper`] is not known either, but only the language
//! can tell which names depend on it. Leave them open, and go through what is inside without
//! recursion to mark the names there.
//!
//! Lengths of names and symbols, and the sizes of facts and documents, have limits of their own.
//!
//! [`check`] tests most of this for a language. `tests/toy/language.rs` is a small language
//! that does all of it, to start from.
//!
//! Frigg uses a language as soon as it is in the list `RESOLVERS` of
//! `crates/cli/src/languages/resolvers.rs`.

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
    Declaration, Definition, Document, Guess, Occurrence, Place, SymbolKind, Target, Writer,
};
pub use state::{File, Summary, update, version};
pub use stored::{In, Mixer, Name, Out, Stored, Written};
pub use symbols::{
    Key, OPEN_PREFIX, OUTSIDE_PREFIX, SYMBOL_PREFIX, Suffix, Symbols, open_symbol, outside_symbol,
};
pub use view::View;

/// A programming language, or several whose files refer to each other.
///
/// See the [documentation of the crate](crate) for what its functions have to keep to.
pub trait Language: Sync + Sized {
    /// A word for the symbols, such as `go`.
    const NAME: &'static str;
    /// Raise this when the same files give other results than before, or when a type that the state
    /// contains changes. A new version of the crate does the same.
    const VERSION: u64;

    /// What a file declares, without places. Defined with [`stored!`].
    type Facts: Stored + Send;
    /// The files put together.
    type Project: Sync;
    /// What a file can want to know about the project. Defined with [`stored!`], with [`Name`] and
    /// [`Key`] for what it is about.
    type Question: Stored + Clone + Eq + Hash + Send + Sync;
    /// Everything that a file learns from asking. Defined with [`written!`], and cheap to clone,
    /// because it refers to the project.
    type Answer<'p>: Written + Clone;

    /// What a file is for this language. `None` if it has nothing to do with it.
    fn role(&self, path: &str) -> Option<Role>;

    /// Paths and texts that belong to every project, such as what the standard library declares.
    /// They are read like other files, but have no documents.
    fn library(&self) -> &[(&str, &str)] {
        &[]
    }

    /// How the symbol for open places writes a name. Names that mean the same need the same
    /// symbol, so this removes what does not tell names apart, such as `r#` in Rust or the case in
    /// some languages.
    fn open_name<'n>(&self, written: &'n str) -> Cow<'n, str> {
        Cow::Borrowed(written)
    }

    /// Whether an open place most likely means the only symbol of the project that has its name, if
    /// their files have to do with each other. Frigg then lists the place among the references of
    /// the symbol, as a guess.
    ///
    /// Measure this first. In PHP, Python, Lua and Goose three of four such places or more are right,
    /// but in Rust most of them mean something from outside of the project.
    fn can_guess(&self, _guess: &Guess<'_>) -> bool {
        false
    }

    /// Whether names that are said to be from [outside](Writer::outside) can be relied on, so that
    /// "nothing in the repository declares this `push`" is a complete answer. The name is as the file
    /// writes it.
    ///
    /// Measure this first, at 200 or more of these names that the project also declares somewhere.
    /// Fewer than one in 200 may be wrong.
    fn is_sure_of_outside(&self, _written: &str) -> bool {
        false
    }

    /// How many bytes of memory a run needs at its peak for files of these sizes.
    ///
    /// Frigg does not begin a run that needs too much. A language that needs little even for the
    /// largest repositories can leave this out. Nobody lists the files before the first size is asked
    /// for.
    fn peak_memory(&self, _sizes: impl Iterator<Item = u64>) -> u64 {
        0
    }

    /// Reads what a file declares. `None` says that this is not known, for example because the
    /// parser gave up, and not that there is nothing.
    fn declare(&self, path: &str, text: &str, budget: &Budget) -> Option<Self::Facts>;

    /// Puts the files together and names what they declare. `sources` begins with the library, and
    /// then has all files in the order of their paths.
    fn project(
        &self,
        sources: Vec<Source<Self::Facts>>,
        symbols: &mut Symbols,
        budget: &Budget,
    ) -> Self::Project;

    /// Answers a question, or returns `None` if the project has nothing like that.
    ///
    /// Many files can ask the same, and later runs ask it again. What takes long belongs into the
    /// project. Do not keep something here for later answers: an answer has to take the same steps
    /// whoever asks first.
    fn answer<'p>(
        &self,
        project: &'p Self::Project,
        question: &Self::Question,
        budget: &Budget,
    ) -> Option<Self::Answer<'p>>;

    /// Finds what the names in a file refer to, and what it defines where.
    fn resolve(&self, path: &str, text: &str, view: &View<'_, Self>, out: &mut Writer<'_, Self>);
}

/// What a file is for a language.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// Code, which gets a document.
    Source,
    /// Something else that says how files fit together, such as `go.mod`.
    Manifest,
    /// Code in another language that can use what this one declares, such as a Vue component for
    /// TypeScript. It declares nothing, so [`declare`](Language::declare) and
    /// [`project`](Language::project) do not see it, and a project of only such files has no index.
    ///
    /// Its document has no symbol for the file. Without it, a list of all uses would look complete,
    /// so `resolve` marks every name in it as open that the project could have.
    Consumer,
}

/// A file and what it declares.
#[derive(Debug)]
pub struct Source<F> {
    pub path: String,
    /// `None` if nobody knows what the file declares, also if it cannot be read. It could be
    /// anything, so names that may come from it have to stay open. This can be any file with a
    /// [`Role`], so also a manifest.
    pub facts: Option<F>,
}
