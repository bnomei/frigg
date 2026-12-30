//! Blood navigation from project declarations and bundled standard library signatures.
//! The outline and resolver share name limits and declaration parsing.

use std::path::Path;

mod declarations;
mod resolver;
mod scip;
mod skeleton;

pub use scip::Blood;
pub use skeleton::parse_blood_declarations;

/// Limit source size because the parse tree can take 40 times as many bytes.
pub fn parser() -> frigg_syntax::Parser {
    frigg_syntax::Parser::new(frigg_grammar_blood::LANGUAGE.into()).with_longest_source(2 << 20)
}

/// Matches the Blood extension, including manifest files.
pub fn is_blood_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("blood"))
}

/// Skip full names with oversized components rather than copying a long namespace per symbol.
pub const MAX_NAME_BYTES: usize = 256;
/// Cap outline growth from dense declarations such as `A,` in an enum. The resolver
/// also counts fields and treats an over-budget file as unreadable.
pub const MAX_DECLARATIONS: usize = 1 << 16;

/// `package.blood` and `workspace.blood` hold package metadata, not program source.
pub fn is_blood_manifest_path(path: &Path) -> bool {
    matches!(
        path.file_name().and_then(|name| name.to_str()),
        Some("package.blood" | "workspace.blood")
    )
}

/// The dotted path that `text` starts with.
pub fn path_prefix(text: &str) -> &str {
    text.split(|ch| !is_path_char(ch)).next().unwrap_or(text)
}

pub fn last_segment(path: &str) -> &str {
    path.rsplit('.').next().unwrap_or(path)
}

pub fn starts_uppercase(text: &str) -> bool {
    text.starts_with(|first: char| first.is_ascii_uppercase())
}

pub fn is_path_char(ch: char) -> bool {
    ch.is_alphanumeric() || matches!(ch, '_' | '.' | '#')
}
