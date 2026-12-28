//! Lua language adapter for tree-sitter symbol extraction.
//!
//! Registered through the language registry for indexer symbol corpora and MCP structural tools;
//! extension-gated parsing skips unrelated paths.

use std::ops::Range;
use std::path::Path;

use frigg_syntax::Node;

use crate::indexer::SymbolKind;

use super::registry::{SymbolReader, node_field_text, node_name_text};

pub(crate) fn is_lua_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("lua"))
}

/// The reader for nodes of this kind, if they can declare a symbol.
pub(super) fn symbol_reader(kind: &str) -> Option<SymbolReader> {
    (kind == "function_declaration").then_some(function_symbol)
}

fn function_symbol(source: &str, node: Node<'_>) -> Option<(SymbolKind, String)> {
    let name_node = node.child_by_field_name("name")?;
    match name_node.kind() {
        "method_index_expression" => {
            node_field_text(name_node, source, "method").map(|name| (SymbolKind::Method, name))
        }
        "dot_index_expression" => {
            node_field_text(name_node, source, "field").map(|name| (SymbolKind::Function, name))
        }
        _ => node_name_text(name_node, source)
            .or_else(|| node_name_text(node, source))
            .map(|name| (SymbolKind::Function, name)),
    }
}

/// Whether the line calls the name in this range of it. A call does not need parentheses: `f "x"`,
/// `f {}` and `f [[x]]` are calls too.
pub(crate) fn is_called(line: &str, name: Range<usize>) -> bool {
    let (Some(before), Some(mut after)) = (line.get(..name.start), line.get(name.end..)) else {
        return false;
    };
    // A type in an annotation, with a remark behind it.
    if before.trim_start().starts_with("--") {
        return false;
    }
    // `a["name"]()` calls it, but `require "name"` does not.
    if let Some(quote @ ('"' | '\'')) = before.chars().next_back() {
        let bracket = after.strip_prefix(quote).map(str::trim_start);
        let Some(rest) = bracket.and_then(|bracket| bracket.strip_prefix(']')) else {
            return false;
        };
        after = rest;
    }
    let after = after.trim_start();
    let has_argument = after.starts_with(['(', '{', '"', '\''])
        || after.starts_with("[[")
        || after.starts_with("[=");
    // `function a.name(` declares it. A name can be as long as the line, so this comes last.
    let is_part_of_name = |ch: char| ch.is_alphanumeric() || matches!(ch, '_' | '.' | ':');
    let statement = || before.trim_end_matches(is_part_of_name).trim_end();
    has_argument && !statement().ends_with("function")
}

#[cfg(test)]
mod tests {
    use super::is_called;

    /// The name stands between `<` and `>`.
    #[test]
    fn a_call_needs_no_parentheses() {
        let is_called = |text: &str| {
            let (before, rest) = text.split_once('<').expect("the name has a start");
            let (name, after) = rest.split_once('>').expect("the name has an end");
            let range = before.len()..before.len() + name.len();
            is_called(&format!("{before}{name}{after}"), range)
        };
        for text in [
            "<run>(1)",
            "it:<run> (1)",
            "local x = it.<run>{ 1 }",
            "<run> 'x'",
            "<run>\"x\"",
            "<run>[[x]]",
            "<run> [==[x]==]",
            "it['<run>'](1)",
            "it[ \"<run>\" ] {}",
            "my_function = <run>(1)",
        ] {
            assert!(is_called(text), "{text}");
        }
        for text in [
            "<run>",
            "<run> = {}",
            "<run>[1](2)",
            "<run>.it()",
            "require '<run>'",
            "require(\"<run>\")",
            "it['<run>'] = f(1)",
            "function <run>(x)",
            "local function <run> (x)",
            "function it.of:<run>(x)",
            "  ---@param x <Run> (the last one)",
        ] {
            assert!(!is_called(text), "{text}");
        }
    }
}
