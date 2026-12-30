//! Goose outlines and qualified names for navigation. Declarations can override the file
//! namespace, yielding names such as `main`, `image::blur` and `image::Shape.Circle`.
//! Goose has functions rather than methods: `x.f(a)` calls `f(x, a)`.

mod imports;
mod mentions;
mod scopes;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use frigg_syntax::Node;

use crate::indexer::{SourceSpan, SymbolDefinition, SymbolKind, SymbolsByName, source_span};

use super::blood::BloodNameMatch;
use super::registry::{SymbolLanguage, parser_for_language};

pub(crate) use imports::{GooseImport, GooseImports, goose_imports};
pub(crate) use mentions::{GooseReferences, GooseSymbols, goose_symbols_at};

pub(crate) fn is_goose_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("goose"))
}

/// Recognizes test files by filename conventions such as `x_test` and `test_x`.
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

/// Collects unqualified declarations in source order, including nested functions
/// but only top-level variables.
pub(crate) fn goose_declarations(
    source: &str,
    root: Node<'_>,
) -> Vec<(SymbolKind, String, SourceSpan)> {
    let mut declarations = Vec::new();
    // Exclude variables inside functions, initializers and potentially local error regions.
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
        // Invalid bindings such as `let a, a = f();` must not duplicate a symbol.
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

/// Builds full names from `file_symbol_indices` in source order. Namespaces and
/// nested functions have no project-wide full name.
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

/// Keep only the part after the function name, never a body or a second copy of the
/// qualified name. Use syntax boundaries: defaults can contain braces and semicolons.
pub(crate) fn goose_signature_suffixes(
    source: &str,
    symbols: &[SymbolDefinition],
    file_symbol_indices: &[usize],
) -> Vec<(usize, Box<str>)> {
    const MAX_BYTES: usize = 256;
    let functions = file_symbol_indices
        .iter()
        .copied()
        .filter(|&index| symbols[index].kind == SymbolKind::Function)
        .map(|index| (symbols[index].span.start_byte, index))
        .collect::<HashMap<_, _>>();
    if functions.is_empty() {
        return Vec::new();
    }
    let Some(tree) = parser_for_language(SymbolLanguage::Goose)
        .ok()
        .and_then(|mut parser| parser.parse(source))
    else {
        return Vec::new();
    };
    tree.root_node()
        .descendants()
        .filter(|node| matches!(node.kind(), "function_declaration" | "extern_member"))
        .filter_map(|node| {
            let &index = functions.get(&node.start_byte())?;
            let parameters = node.child_by_field_name("parameters")?;
            let first = node
                .child_by_field_name("type_parameters")
                .unwrap_or(parameters);
            let last = node
                .children_by_field_name("result")
                .last()
                .unwrap_or(parameters);
            let text = source.get(first.start_byte()..last.end_byte())?;
            let mut suffix = text[..text.floor_char_boundary(MAX_BYTES)]
                .lines()
                .map(str::trim)
                .collect::<Vec<_>>()
                .join(" ");
            if text.len() > MAX_BYTES {
                suffix.push('…');
            }
            Some((index, suffix.into_boxed_str()))
        })
        .collect()
}

/// `fn image::blur` selects `image`, `fn ::main` selects the global namespace (`""`),
/// and an unqualified name inherits the file namespace (`None`).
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

/// The empty namespace denotes a global declaration.
fn namespace_of(full_name: &str) -> &str {
    full_name
        .split_once("::")
        .map_or("", |(namespace, _)| namespace)
}

/// Fills missing containers from namespaces, preferring a matching declaration in the same file.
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

/// Classifies Goose and Rattle paths such as `image::blur`, `::main` or `Shape.Circle`.
pub(crate) fn scoped_symbols_named(
    query: &str,
    symbols: &[SymbolDefinition],
    symbols_by_name: SymbolsByName<'_>,
    full_names: &[Option<Box<str>>],
) -> Vec<(usize, BloodNameMatch)> {
    let Some(leaf_start) = query.rfind([':', '.']).map(|separator| separator + 1) else {
        return Vec::new();
    };
    let leaf = &query[leaf_start..];
    let (query, is_global) = match query.strip_prefix("::") {
        Some(query) => (query, true),
        None => (query, false),
    };
    let query_lower = query.to_ascii_lowercase();
    symbols_by_name
        .starting_with(leaf)
        .filter_map(|index| {
            let rooted = match symbols[index].language {
                SymbolLanguage::Goose => false,
                SymbolLanguage::Rattle => query.starts_with("crate::"),
                _ => return None,
            };
            let start = if rooted { "crate::".len() } else { 0 };
            let query = &query[start..];
            let is_tail = |name: &str, tail: &str| {
                name.strip_suffix(tail).is_some_and(|rest| {
                    rest.is_empty() || (!is_global && !rooted && rest.ends_with("::"))
                })
            };
            let name = full_names[index].as_deref()?;
            let name_match = if name == query {
                BloodNameMatch::Whole
            } else if is_tail(name, query) {
                BloodNameMatch::Tail
            } else {
                let name = name.to_ascii_lowercase();
                let unmatched = symbols[index].name.len() - leaf.len();
                if !is_tail(&name[..name.len() - unmatched], &query_lower[start..]) {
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
