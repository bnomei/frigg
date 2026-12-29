//! The standard library of Nim as [`library.nim`](../../src/library.nim) has it.

use std::sync::OnceLock;

/// Paths start with this. Files of a repository cannot, because the sign has another meaning in
/// the paths of Nim.
pub(crate) const PLACE: &str = "$std/";

/// The modules by path, such as `$std/strutils.nim`.
pub(crate) fn modules() -> &'static [(&'static str, &'static str)] {
    static MODULES: OnceLock<Vec<(&str, &str)>> = OnceLock::new();
    MODULES.get_or_init(|| {
        let parts = include_str!("library.nim").split("#module ").skip(1);
        parts.filter_map(|part| part.split_once('\n')).collect()
    })
}

/// The directories of the standard library inside of the directory `lib`, for a repository that
/// has the library itself.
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
