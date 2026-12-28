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
//! - A glob import from another crate inside of a block can bring in a name that the module around
//!   the block declares too. The link then goes to the declaration.
//! - A module whose file is missing, too large or too costly to parse can add a method to a type of
//!   another file. A call with the name of a method of a trait then goes to the trait.
//!
//! Nothing in the code that can be read tells these cases, and to guard against either of the first
//! two would open more than a thousand right links in ruff alone.
//!
//! The work for what all files share has a limit, and the work for each file too, so that no
//! repository can occupy the machine. Real projects stay far below. After the first limit all names
//! are open, and after the second those in the rest of the file.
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
mod work;

pub use state::{File, Summary, update, version};
pub use symbols::{
    Declaration, Document, OPEN_PREFIX, Occurrence, Place, SYMBOL_PREFIX, SymbolKind, open_symbol,
};
