//! Rust SCIP resolution from repository sources, Cargo manifests and bundled standard
//! library signatures. [`Rust`] builds a shared module graph and resolves bodies per file.
//! It does not run Cargo, project code, build scripts or procedural macros.
//!
//! An open reference may target a project declaration. An outside reference rules
//! out project declarations. Missing information can still redirect a link:
//!
//! - An external derive can generate a nearer method, such as a field getter.
//! - An external trait method on `String` or `Box<T>` can precede one on `str` or `T`.
//! - A block-local external glob can shadow a module declaration.
//! - A missing or unparsed module can hide an inherent method that precedes a trait method.
//!
//! `write!` and `writeln!` link a resolved project `write_fmt` on the `!`. Otherwise
//! only explicit names count as uses. Indexing and range syntax do not reference
//! `Index::index` or `RangeFull`; `use std::io::{self}` counts `io`, not `self`.
//! Project work exhaustion leaves references open across files; a file cutoff affects
//! only the remaining lookups in that file.

mod ast;
mod body;
mod cargo;
mod cfg;
mod infer;
mod language;
mod lower;
mod project;
mod resolve;
mod stable;
mod store;
mod symbols;
mod syntax;
mod tokens;
mod toml;
mod types;
mod work;

pub use cargo::Workspace;
pub use language::{Answer, Dialect, Facts, Known, Question, Rust, resolve};
