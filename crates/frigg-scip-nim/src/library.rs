//! Loads the `#module` sections of `library.nim` as virtual standard library sources.
//! `examples/library.rs` generates the bundle from Nim's `lib/` tree.

use std::sync::OnceLock;

/// Synthetic prefix reserved for bundled modules, e.g. `$std/strutils.nim`.
pub(crate) const PLACE: &str = "$std/";

pub(crate) fn modules() -> &'static [(&'static str, &'static str)] {
    static MODULES: OnceLock<Vec<(&str, &str)>> = OnceLock::new();
    MODULES.get_or_init(|| {
        let parts = include_str!("library.nim").split("#module ").skip(1);
        parts.filter_map(|part| part.split_once('\n')).collect()
    })
}

/// Search order under `lib/` when indexing the Nim repository itself.
pub(crate) const DIRECTORIES: &[&str] = &[
    "std",
    "pure",
    "pure/collections",
    "pure/concurrency",
    "core",
    "impure",
    "js",
    "posix",
    "windows",
    "wrappers",
    "wrappers/linenoise",
    "deprecated/pure",
    "arch",
    "",
];
