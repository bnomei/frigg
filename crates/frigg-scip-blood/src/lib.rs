//! [`Blood`] indexes repository text and bundled standard library signatures without
//! a Blood toolchain. The CLI also uses [`parse_blood_declarations`] for file outlines.

use std::path::Path;

mod declarations;
mod resolver;
mod scip;
mod skeleton;

pub use scip::Blood;
pub use skeleton::parse_blood_declarations;

/// Limits full Blood parses to 2 MiB because a tree can reach 40 times the source size.
/// Larger inputs within the parser's hard limit yield a file-wide error tree.
pub fn parser() -> frigg_syntax::Parser {
    frigg_syntax::Parser::new(frigg_grammar_blood::LANGUAGE.into()).with_longest_source(2 << 20)
}

/// Matches the `.blood` extension case-insensitively, including manifest files.
pub fn is_blood_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("blood"))
}

/// Byte limit on the written path and namespace separately, before qualification.
/// This bounds the cost of repeating a long namespace for every symbol.
pub const MAX_NAME_BYTES: usize = 256;
/// The CLI truncates outlines at this count. The resolver also counts fields and
/// treats an over-budget file as unreadable rather than indexing a partial declaration set.
pub const MAX_DECLARATIONS: usize = 1 << 16;

/// Recognizes the exact filenames `package.blood` and `workspace.blood`, unlike
/// the case-insensitive extension check in [`is_blood_path`].
pub fn is_blood_manifest_path(path: &Path) -> bool {
    matches!(
        path.file_name().and_then(|name| name.to_str()),
        Some("package.blood" | "workspace.blood")
    )
}

/// Leading run of Blood path characters, including `.` and the `#` in raw identifiers.
/// This does not validate the path or strip `r#`.
pub fn path_prefix(text: &str) -> &str {
    text.split(|ch| !is_path_char(ch)).next().unwrap_or(text)
}

/// Unqualified spelling of a dotted path, empty if the path ends in `.`.
pub fn last_segment(path: &str) -> &str {
    path.rsplit('.').next().unwrap_or(path)
}

/// ASCII capitalization heuristic for distinguishing type names from namespaces.
pub fn starts_uppercase(text: &str) -> bool {
    text.starts_with(|first: char| first.is_ascii_uppercase())
}

/// Tests a character for path scanning, not identifier validity at a given position.
pub fn is_path_char(ch: char) -> bool {
    ch.is_alphanumeric() || matches!(ch, '_' | '.' | '#')
}
