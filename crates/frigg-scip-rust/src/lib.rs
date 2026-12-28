//! Finds what the names in the Rust files of a repository refer to.
//!
//! [`update`] reads the declarations of all files, builds the modules of all crates from them, and
//! then resolves the bodies of each file on its own. It works from the source text and the
//! manifests alone: nothing is built, no macro or build script runs, and nothing outside of the
//! repository is read. What the standard library declares comes with this crate.
//!
//! A name that the code does not settle, for example because it comes from a macro of another
//! crate, is marked with [`open_symbol`] instead of being guessed.
//!
//! Some links can still be wrong:
//!
//! - A derive macro of another crate can add a method with the name of a field, as
//!   `#[derive(Getters)]` does. The link then goes to a method with this name that is further away.
//! - An imported trait of another crate can add a method to `String` or `Box<T>` that has the name
//!   of a method of `str` or `T` in the repository. The link then goes to the latter.
//! - A macro that is declared in a function and called in the arguments of another macro can take a
//!   variable of the other macro for one of the function.
//! - Lengths of arrays and values of const parameters do not tell impls apart.
//!
//! Nothing in the repository tells the first two, and to guard against either would open more than
//! a thousand right links in ruff alone.
//!
//! The returned state lets the next run continue. It then parses only the files that changed, and
//! resolves only those whose text or whose view of the project is another one.

mod ast;
mod body;
mod cargo;
mod cfg;
mod infer;
mod lower;
mod project;
mod resolve;
mod stable;
mod state;
mod store;
mod symbols;
mod syntax;
mod tokens;
mod toml;
mod types;

pub use state::{File, Summary, update, version};
pub use symbols::{
    Declaration, Document, Occurrence, Place, SYMBOL_PREFIX, SymbolKind, open_symbol,
};
