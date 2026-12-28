//! Goose language adapter: declarations and file roles.

use std::collections::HashSet;
use std::path::Path;

use frigg_syntax::Node;

use crate::indexer::{SourceSpan, SymbolKind, source_span};

pub(crate) fn is_goose_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("goose"))
}

/// Goose has no test runner, so only the file name tells a test: `x_test`, `test_x` and so on.
pub(crate) fn is_goose_test_path(path: &Path) -> bool {
    is_goose_path(path)
        && path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .is_some_and(|stem| {
                ["test", "tests"].iter().any(|word| {
                    stem.strip_prefix(word)
                        .is_some_and(|rest| rest.is_empty() || rest.starts_with('_'))
                        || stem
                            .strip_suffix(word)
                            .is_some_and(|rest| rest.ends_with('_'))
                })
            })
}

/// Declarations of one file in source order: kind, name without its namespace, and span.
///
/// Functions inside functions count, as they have names and can be called. Variables count only at
/// the top level.
pub(crate) fn goose_declarations(
    source: &str,
    root: Node<'_>,
) -> Vec<(SymbolKind, String, SourceSpan)> {
    let mut declarations = Vec::new();
    // Up to here, a variable belongs to a function, to the value of another variable, or to source
    // that does not parse and may be the inside of a function.
    let mut locals_end = 0;
    for node in root.descendants() {
        let kind = match node.kind() {
            "namespace_declaration" => SymbolKind::Module,
            "struct_declaration" => SymbolKind::Struct,
            "enum_declaration" => SymbolKind::Enum,
            "enum_variant" => SymbolKind::EnumCase,
            "type_alias_declaration" => SymbolKind::TypeAlias,
            "extern_member" => SymbolKind::Function,
            "function_declaration" => {
                locals_end = locals_end.max(node.end_byte());
                SymbolKind::Function
            }
            "variable_declaration" if node.start_byte() >= locals_end => {
                locals_end = node.end_byte();
                if node.children().any(|child| child.kind() == "var") {
                    SymbolKind::Static
                } else {
                    SymbolKind::Const
                }
            }
            _ if node.is_error() => {
                locals_end = locals_end.max(node.end_byte());
                continue;
            }
            _ => continue,
        };
        // `let a, a = f();` is an error, but both would be the same symbol.
        let mut names = HashSet::from([""]);
        for name in node.children_by_field_name("name") {
            let name = name.child_by_field_name("name").unwrap_or(name);
            let name = name.utf8_text(source.as_bytes()).unwrap_or_default();
            if names.insert(name) {
                declarations.push((kind, name.to_owned(), source_span(node)));
            }
        }
    }
    declarations
}
