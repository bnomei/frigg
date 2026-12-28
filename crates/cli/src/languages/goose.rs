//! Goose language adapter: declarations, file roles, and the names navigation relies on.
//!
//! Goose has functions but no methods: `x.f(a)` is `f(x, a)`. A file can put its declarations in
//! one namespace, and a declaration can write another one itself, as in `fn image::blur`. So full
//! names are `main`, `image::blur` and, for a variant of an enum, `image::Shape.Circle`.

mod imports;
mod mentions;
mod scopes;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use frigg_syntax::Node;

use crate::indexer::{SourceSpan, SymbolDefinition, SymbolKind, source_span};

use super::blood::BloodNameMatch;
use super::registry::SymbolLanguage;

pub(crate) use imports::{GooseImport, GooseImports, goose_imports};
pub(crate) use mentions::{GooseReferences, GooseSymbols, goose_symbol_at};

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

/// Full names of one file's declarations. `file_symbol_indices` must be in source order.
///
/// Namespaces have none, and neither have functions inside functions, which only the code around
/// them can call.
pub(crate) fn goose_symbol_names(
    source: &str,
    symbols: &[SymbolDefinition],
    file_symbol_indices: &[usize],
) -> Vec<(usize, String)> {
    let file_namespace = file_symbol_indices
        .iter()
        .map(|index| &symbols[*index])
        .find(|symbol| symbol.kind == SymbolKind::Module)
        .map_or("", |symbol| symbol.name.as_str());
    let mut names: Vec<(usize, String)> = Vec::new();
    let mut enum_name = String::new();
    let mut function_end = 0;
    for &index in file_symbol_indices {
        let symbol = &symbols[index];
        let name = match symbol.kind {
            SymbolKind::Module => continue,
            SymbolKind::Function if symbol.span.start_byte < function_end => continue,
            SymbolKind::EnumCase => format!("{enum_name}.{}", symbol.name),
            _ => {
                let namespace = source
                    .get(symbol.span.start_byte..symbol.span.end_byte)
                    .and_then(|declaration| written_namespace(declaration, &symbol.name))
                    .unwrap_or(file_namespace);
                if namespace.is_empty() {
                    symbol.name.clone()
                } else {
                    format!("{namespace}::{}", symbol.name)
                }
            }
        };
        match symbol.kind {
            SymbolKind::Function => function_end = symbol.span.end_byte,
            SymbolKind::Enum => enum_name.clone_from(&name),
            _ => {}
        }
        names.push((index, name));
    }
    names
}

/// The namespace that a declaration writes in front of its name: `image` for `fn image::blur`, and
/// an empty one for `fn ::main`.
fn written_namespace<'a>(declaration: &'a str, name: &str) -> Option<&'a str> {
    let is_keyword = |word: &&str| {
        matches!(
            *word,
            "fn" | "thread_fn" | "struct" | "enum" | "type" | "let" | "var" | "const"
        )
    };
    let mut previous = ["", ""];
    for token in tokens(declaration)
        .skip_while(|token| !is_keyword(token))
        .skip(1)
    {
        if token == name {
            let [namespace, separator] = previous;
            let is_named = namespace.starts_with(is_name_char);
            return (separator == "::").then_some(if is_named { namespace } else { "" });
        }
        previous = [previous[1], token];
    }
    None
}

/// Names, `::` and other characters of `source`, without strings and comments.
fn tokens(source: &str) -> impl Iterator<Item = &str> {
    let mut rest = source;
    std::iter::from_fn(move || {
        loop {
            rest = rest.trim_start();
            let (opening, closing) = [("\"", "\""), ("//", "\n"), ("/*", "*/")]
                .into_iter()
                .find(|(opening, _)| rest.starts_with(opening))
                .unwrap_or_default();
            if opening.is_empty() {
                break;
            }
            rest = rest[opening.len()..].split_once(closing)?.1;
        }
        let first = rest.chars().next()?;
        let end = if is_name_char(first) {
            rest.find(|ch| !is_name_char(ch)).unwrap_or(rest.len())
        } else if rest.starts_with("::") {
            2
        } else {
            first.len_utf8()
        };
        let (token, after) = rest.split_at(end);
        rest = after;
        Some(token)
    })
}

fn is_name_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_'
}

/// The namespace in a full name, which is empty for names outside of all namespaces.
fn namespace_of(full_name: &str) -> &str {
    full_name
        .split_once("::")
        .map_or("", |(namespace, _)| namespace)
}

/// Makes the namespace of a declaration its container, unless it is part of another declaration.
pub(crate) fn assign_goose_containers(
    symbols: &[SymbolDefinition],
    symbols_by_relative_path: &BTreeMap<String, Vec<usize>>,
    full_names: &[Option<Box<str>>],
    container_by_index: &mut [Option<usize>],
) {
    let is_namespace = |index: &&usize| {
        let symbol = &symbols[**index];
        symbol.language == SymbolLanguage::Goose && symbol.kind == SymbolKind::Module
    };
    let mut namespaces: HashMap<&str, usize> = HashMap::new();
    for index in symbols_by_relative_path
        .values()
        .flatten()
        .filter(is_namespace)
    {
        namespaces.entry(&symbols[*index].name).or_insert(*index);
    }
    for file_symbol_indices in symbols_by_relative_path.values() {
        let file_namespace = file_symbol_indices.iter().find(is_namespace).copied();
        for &index in file_symbol_indices {
            if symbols[index].language != SymbolLanguage::Goose {
                break;
            }
            let Some(full_name) = full_names[index].as_deref() else {
                continue;
            };
            if container_by_index[index].is_none() {
                let namespace = namespace_of(full_name);
                container_by_index[index] = file_namespace
                    .filter(|index| symbols[*index].name == namespace)
                    .or_else(|| namespaces.get(namespace).copied());
            }
        }
    }
}

/// Symbols that a query such as `image::blur`, `::main` or `Shape.Circle` can mean.
pub(crate) fn goose_symbols_named(
    query: &str,
    symbols: &[SymbolDefinition],
    indices_by_lower_name: &BTreeMap<String, Vec<usize>>,
    full_names: &[Option<Box<str>>],
) -> Vec<(usize, BloodNameMatch)> {
    let Some(leaf_start) = query.rfind([':', '.']).map(|separator| separator + 1) else {
        return Vec::new();
    };
    let leaf = query[leaf_start..].to_ascii_lowercase();
    let (query, is_global) = match query.strip_prefix("::") {
        Some(query) => (query, true),
        None => (query, false),
    };
    let query_lower = query.to_ascii_lowercase();
    // `Shape.Circle` leaves out the namespace of the enum. After `::`, there is none.
    let is_tail = |name: &str, tail: &str| {
        name.strip_suffix(tail)
            .is_some_and(|rest| rest.is_empty() || (!is_global && rest.ends_with("::")))
    };
    indices_by_lower_name
        .range(leaf.clone()..)
        .take_while(|(name, _)| name.starts_with(&leaf))
        .flat_map(|(_, indices)| indices)
        .filter(|index| symbols[**index].language == SymbolLanguage::Goose)
        .filter_map(|&index| {
            let name = full_names[index].as_deref()?;
            let name_match = if name == query {
                BloodNameMatch::Whole
            } else if is_tail(name, query) {
                BloodNameMatch::Tail
            } else {
                let name = name.to_ascii_lowercase();
                let unmatched = symbols[index].name.len() - leaf.len();
                if !is_tail(&name[..name.len() - unmatched], &query_lower) {
                    return None;
                }
                if unmatched == 0 {
                    BloodNameMatch::IgnoringCase
                } else {
                    BloodNameMatch::Prefix
                }
            };
            Some((index, name_match))
        })
        .collect()
}
