//! Lua function symbols and call detection. Colon declarations define methods;
//! dotted declarations and named function bindings define functions.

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

pub(super) fn symbol_reader(kind: &str) -> Option<SymbolReader> {
    match kind {
        "function_declaration" => Some(function_symbol),
        "field" | "assignment_statement" => Some(function_binding),
        _ => None,
    }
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

/// The binding spans both the name and the function body. Neither the anonymous
/// function alone nor its enclosing table has the right range for call ownership.
fn function_binding(source: &str, node: Node<'_>) -> Option<(SymbolKind, String)> {
    // One assignment span cannot distinguish multiple names or initializers.
    let single = |list, field| {
        let list = node.named_children().find(|child| child.kind() == list)?;
        let mut items = list.children_by_field_name(field);
        let item = items.next()?;
        items.next().is_none().then_some(item)
    };
    let mut value = if node.kind() == "field" {
        node.child_by_field_name("value")?
    } else {
        single("expression_list", "value")?
    };
    while value.kind() == "parenthesized_expression" {
        value = value.named_children().find(|child| !child.is_extra())?;
    }
    if value.kind() != "function_definition" {
        return None;
    }

    let (key, bracketed) = if node.kind() == "field" {
        (
            node.child_by_field_name("name")?,
            node.children().next()?.kind() == "[",
        )
    } else {
        let target = single("variable_list", "name")?;
        // In `get().run = function() end`, `get()` is not a call from `run`.
        if target
            .descendants()
            .any(|part| part.kind() == "function_call")
        {
            return None;
        }
        (
            target.child_by_field_name("field").unwrap_or(target),
            target.kind() == "bracket_index_expression",
        )
    };
    // `[key]` evaluates a variable, unlike `key` or `["key"]`.
    let name = match (bracketed, key.kind()) {
        (false, "identifier") => key,
        (true, "string") => key.child_by_field_name("content")?,
        _ => return None,
    };
    if name.children().next().is_some() {
        return None; // Escaped string content has no literal name span.
    }
    let text = source.get(name.byte_range())?;
    (!text.is_empty()).then(|| (SymbolKind::Function, text.to_owned()))
}

/// Checks a byte range for a call, including `f "x"`, `f {}` and `f [[x]]` without parentheses.
pub(crate) fn is_called(line: &str, name: Range<usize>) -> bool {
    let (Some(before), Some(mut after)) = (line.get(..name.start), line.get(name.end..)) else {
        return false;
    };
    // Parenthesized text after a type annotation is not an argument list.
    if before.trim_start().starts_with("--") {
        return false;
    }
    // `a["name"]()` calls the indexed function; `require "name"` passes a string.
    if let Some(quote @ ('"' | '\'')) = before.chars().next_back() {
        let bracket = after.strip_prefix(quote).map(str::trim_start);
        let Some(rest) = bracket.and_then(|bracket| bracket.strip_prefix(']')) else {
            return false;
        };
        after = rest;
    }
    let after = after.trim_start();
    let has_argument = after.starts_with(['(', '{', '"', '\''])
        || after.starts_with("?(")
        || after.starts_with("[[")
        || after.starts_with("[=");
    // Reject `function a.name(` only after checking for arguments: the name can span the line.
    let is_part_of_name = |ch: char| ch.is_alphanumeric() || matches!(ch, '_' | '.' | ':');
    let statement = || before.trim_end_matches(is_part_of_name).trim_end();
    has_argument && !statement().ends_with("function")
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::is_called;
    use crate::indexer::{SymbolKind, extract_symbols_from_source};
    use crate::languages::SymbolLanguage;

    #[test]
    fn lua_table_function_spans_exclude_siblings_and_file_calls() {
        let source = concat!(
            "local c\nc = {\n",
            "\tset_config = function()\n",
            "\t\tc._setup()\n",
            "\tend,\n",
            "\t_setup = function() end,\n",
            "}\nc._setup()\n",
        );
        let symbols =
            extract_symbols_from_source(SymbolLanguage::Lua, Path::new("config.lua"), source)
                .expect("Lua symbols");
        let spans = symbols
            .iter()
            .map(|symbol| {
                let span = &symbol.span;
                (
                    symbol.kind,
                    symbol.name.as_str(),
                    span.start_line,
                    span.start_column,
                    span.end_line,
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(
            spans,
            [
                (SymbolKind::Function, "set_config", 3, 2, 5),
                (SymbolKind::Function, "_setup", 6, 2, 6),
            ]
        );
    }

    #[test]
    fn lua_function_bindings_require_one_static_name_and_a_direct_function() {
        let source = r#"local helper = function() end
local t = {
    ["load"] = function() end,
    [key] = function() end,
    ['escaped\n'] = function() end,
    alias = helper,
    wrapped = wrap(function() end),
    function() end,
}
t.run = function() end
t['save'] = (function() end)
t[key] = function() end
t.a, t.b = function() end, function() end
t.c = function() end, unrelated()
get().start = function() end
"#;
        let symbols =
            extract_symbols_from_source(SymbolLanguage::Lua, Path::new("bindings.lua"), source)
                .expect("Lua symbols");
        let names = symbols
            .iter()
            .map(|symbol| symbol.name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(names, ["helper", "load", "run", "save"]);
    }

    /// Angle brackets mark the candidate name.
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
            "<run>?(1)",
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
            "<run>?.it()",
            "---@param <run>?(x)",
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
