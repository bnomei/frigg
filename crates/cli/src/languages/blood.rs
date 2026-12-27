//! Blood language adapter: declarations, file roles, and the naming rules navigation relies on.
//!
//! Blood has no imports. A `namespace` line applies until the next one, and a method is declared
//! outside its type as `fn Type.name`, so neither can be read from how the syntax tree nests.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use tree_sitter::Node;

use crate::indexer::{SourceSpan, SymbolDefinition, SymbolKind, source_span};

use super::registry::{SymbolLanguage, node_field_text};
use super::rust::ImplementationMatchCandidate;

pub(crate) fn is_blood_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("blood"))
}

/// `package.blood` and `workspace.blood` hold package metadata, not program source.
pub(crate) fn is_blood_manifest_path(path: &Path) -> bool {
    matches!(
        path.file_name().and_then(|name| name.to_str()),
        Some("package.blood" | "workspace.blood")
    )
}

/// The file names the compiler puts in its test batch. A file named only `spec.blood` is source.
pub(crate) fn is_blood_test_path(path: &Path) -> bool {
    is_blood_path(path)
        && path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .is_some_and(|stem| {
                stem == "tests" || stem.ends_with("_tests") || stem.ends_with("_spec")
            })
}

/// Declarations of one file in source order: kind, name without its owner, and span.
///
/// Items only occur at the top level and directly inside a trait, impl, service or layer, so
/// function bodies are not visited. Spans start after the attributes, as they do for Rust.
pub(crate) fn blood_declarations(
    source: &str,
    root: Node<'_>,
) -> Vec<(SymbolKind, String, SourceSpan)> {
    let mut declarations = Vec::new();
    collect_declarations(source, root, false, &mut declarations);
    declarations
}

fn collect_declarations(
    source: &str,
    parent: Node<'_>,
    is_member: bool,
    declarations: &mut Vec<(SymbolKind, String, SourceSpan)>,
) {
    let mut cursor = parent.walk();
    for node in parent.children(&mut cursor) {
        if node.is_error() {
            collect_declarations(source, node, is_member, declarations);
            continue;
        }
        let Some((kind, name)) = declaration(source, node, is_member) else {
            continue;
        };
        declarations.push((kind, name, declaration_span(node)));
        if matches!(
            node.kind(),
            "trait_item" | "impl_item" | "service_item" | "layer_item" | "enum_item"
        ) {
            collect_declarations(source, node, true, declarations);
        }
    }
}

fn declaration(source: &str, node: Node<'_>, is_member: bool) -> Option<(SymbolKind, String)> {
    let kind = match node.kind() {
        "namespace_item" => {
            let mut cursor = node.walk();
            let path = identifier_texts(source, node.children(&mut cursor));
            return (!path.is_empty()).then(|| (SymbolKind::Module, path.join(".")));
        }
        "impl_item" => {
            let implemented_trait = node_field_text(node, source, "trait")?;
            let implementing_type = node_field_text(node, source, "type")?;
            return Some((
                SymbolKind::Impl,
                format!("impl {implemented_trait} for {implementing_type}"),
            ));
        }
        "test_item" => {
            let title = node_field_text(node, source, "name")?;
            let mut cursor = node.walk();
            let keyword = node
                .children(&mut cursor)
                .map(|child| child.kind())
                .find(|kind| matches!(*kind, "test" | "prop"))?;
            return Some((SymbolKind::Function, format!("{keyword} {title}")));
        }
        "fn_item" => SymbolKind::Function,
        "struct_item" => SymbolKind::Struct,
        "enum_item" => SymbolKind::Enum,
        "variant" => SymbolKind::EnumCase,
        "trait_item" => SymbolKind::Trait,
        "type_item" | "bundle_item" => SymbolKind::TypeAlias,
        "const_item" => SymbolKind::Const,
        // A service declares operations, and a layer is one implementation of it.
        "service_item" => SymbolKind::Interface,
        "layer_item" => SymbolKind::Class,
        _ => return None,
    };

    let mut cursor = node.walk();
    let mut path = identifier_texts(source, node.children_by_field_name("name", &mut cursor));
    let name = path.pop()?;
    let is_method = kind == SymbolKind::Function
        && (is_member
            || path
                .last()
                .is_some_and(|owner| owner.starts_with(|first: char| first.is_ascii_uppercase())));
    Some((if is_method { SymbolKind::Method } else { kind }, name))
}

fn identifier_texts<'tree>(source: &str, nodes: impl Iterator<Item = Node<'tree>>) -> Vec<String> {
    nodes
        .filter(|node| matches!(node.kind(), "identifier" | "raw_identifier"))
        .filter_map(|node| node.utf8_text(source.as_bytes()).ok())
        .map(|text| text.strip_prefix("r#").unwrap_or(text).to_owned())
        .collect()
}

fn declaration_span(node: Node<'_>) -> SourceSpan {
    let mut span = source_span(node);
    let mut cursor = node.walk();
    if let Some(first) = node.children(&mut cursor).find(|child| {
        !matches!(
            child.kind(),
            "attribute" | "pin" | "doc_comment" | "line_comment"
        )
    }) {
        span.start_byte = first.start_byte();
        span.start_line = first.start_position().row + 1;
        span.start_column = first.start_position().column + 1;
    }
    span
}

/// Full dotted names of one file's declarations, as the compiler binds them.
///
/// `file_symbol_indices` must be in source order. Namespaces, impls and tests have no such name.
pub(crate) fn blood_symbol_names(
    source: &str,
    symbols: &[SymbolDefinition],
    file_symbol_indices: &[usize],
) -> Vec<(usize, String)> {
    let mut lowercase_types = HashSet::new();
    for (index, namespace) in namespace_by_symbol(symbols, file_symbol_indices) {
        let symbol = &symbols[index];
        if is_owner_kind(symbol.kind) && !starts_uppercase(&symbol.name) {
            lowercase_types.insert((namespace, symbol.name.as_str()));
        }
    }

    let mut names = Vec::new();
    let mut open_owners: Vec<(usize, String)> = Vec::new();
    for (index, namespace) in namespace_by_symbol(symbols, file_symbol_indices) {
        let symbol = &symbols[index];
        // `Pair.new` belongs to the namespace around it. `std.text.split` is already complete,
        // unless its owner is a lowercase type of this file, as in `fn point.new`.
        let full_name = |written: &str| {
            let is_complete = !starts_uppercase(written)
                && written
                    .rsplit_once('.')
                    .is_some_and(|(owner, _)| !lowercase_types.contains(&(namespace, owner)));
            if is_complete || namespace.is_empty() {
                written.to_owned()
            } else {
                format!("{namespace}.{written}")
            }
        };
        while open_owners
            .last()
            .is_some_and(|(end, _)| *end <= symbol.span.start_byte)
        {
            open_owners.pop();
        }
        if symbol.kind == SymbolKind::Impl {
            if let Some((_, implementing_type)) = impl_paths(&symbol.name) {
                open_owners.push((symbol.span.end_byte, full_name(implementing_type)));
            }
            continue;
        }
        let Some(written) = source
            .get(symbol.span.start_byte..symbol.span.end_byte)
            .and_then(|declaration| written_name(declaration, &symbol.name))
        else {
            continue;
        };
        let name = match open_owners.last() {
            Some((_, owner)) => format!("{owner}.{written}"),
            None => full_name(&written),
        };
        if is_owner_kind(symbol.kind) {
            open_owners.push((symbol.span.end_byte, name.clone()));
        }
        names.push((index, name));
    }
    names
}

/// Fills in the containers that nesting cannot show: the type of `fn Type.name`, which may be
/// declared in another file, and the namespace of everything else.
pub(crate) fn assign_blood_containers(
    symbols: &[SymbolDefinition],
    symbols_by_relative_path: &BTreeMap<String, Vec<usize>>,
    names_by_stable_id: &BTreeMap<String, String>,
    container_by_index: &mut [Option<usize>],
) {
    let mut owners: HashMap<&str, Vec<usize>> = HashMap::new();
    for (index, symbol) in symbols.iter().enumerate() {
        if symbol.language == SymbolLanguage::Blood
            && is_owner_kind(symbol.kind)
            && let Some(name) = names_by_stable_id.get(&symbol.stable_id)
        {
            owners.entry(name).or_default().push(index);
        }
    }
    for file_symbol_indices in symbols_by_relative_path.values() {
        let mut namespace_index = None;
        for &index in file_symbol_indices {
            let symbol = &symbols[index];
            if symbol.language != SymbolLanguage::Blood {
                break;
            }
            if symbol.kind == SymbolKind::Module {
                namespace_index = Some(index);
                continue;
            }
            if container_by_index[index].is_some() {
                continue;
            }
            let owner = names_by_stable_id
                .get(&symbol.stable_id)
                .and_then(|name| name.rsplit_once('.'))
                .map(|(owner, _)| owner);
            container_by_index[index] = owner
                .and_then(|owner| owners.get(owner))
                .and_then(|candidates| {
                    candidates
                        .iter()
                        .find(|candidate| symbols[**candidate].path == symbol.path)
                        .or(candidates.first())
                        .copied()
                })
                .or(namespace_index);
        }
    }
}

/// How well a symbol fits a dotted query. Declaration order is best first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum BloodNameMatch {
    Whole,
    /// The query leaves out the namespace, as in `View.spring` for `native.View.spring`.
    Tail,
    IgnoringCase,
    Prefix,
}

/// Symbols a dotted query such as `std.text.split`, `View.spring` or `View.spr` can mean.
pub(crate) fn blood_symbols_named(
    query: &str,
    symbols: &[SymbolDefinition],
    indices_by_lower_name: &BTreeMap<String, Vec<usize>>,
    names_by_stable_id: &BTreeMap<String, String>,
) -> Vec<(usize, BloodNameMatch)> {
    let query_lower = query.to_ascii_lowercase();
    let Some((_, leaf)) = query_lower.rsplit_once('.') else {
        return Vec::new();
    };
    let is_tail = |name: &str, tail: &str| {
        name.strip_suffix(tail)
            .is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
    };
    indices_by_lower_name
        .range(leaf.to_owned()..)
        .take_while(|(name, _)| name.starts_with(leaf))
        .flat_map(|(_, indices)| indices)
        .filter(|index| symbols[**index].language == SymbolLanguage::Blood)
        .filter_map(|&index| {
            let symbol = &symbols[index];
            let name = names_by_stable_id.get(&symbol.stable_id)?;
            let name_match = if name == query {
                BloodNameMatch::Whole
            } else if is_tail(name, query) {
                BloodNameMatch::Tail
            } else {
                let name = name.to_ascii_lowercase();
                let unmatched = symbol.name.len() - leaf.len();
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

/// The namespace that applies at `line`, which starts at the last `namespace` line before it.
pub(crate) fn blood_namespace_at<'a>(
    symbols_in_order: impl DoubleEndedIterator<Item = &'a SymbolDefinition>,
    line: usize,
) -> &'a str {
    symbols_in_order
        .rev()
        .find(|symbol| symbol.kind == SymbolKind::Module && symbol.line <= line)
        .map_or("", |symbol| symbol.name.as_str())
}

/// The dotted path written up to the end of the identifier at `offset`, such as `std.text.split`.
///
/// The path starts with a dot when something other than a name comes first, as in `.Paid` or
/// `load().close`.
pub(crate) fn blood_path_at(line: &str, offset: usize) -> Option<&str> {
    let bytes = line.as_bytes();
    if !is_identifier_byte(*bytes.get(offset)?) {
        return None;
    }
    let end = offset
        + bytes[offset..]
            .iter()
            .take_while(|byte| is_identifier_byte(**byte))
            .count();
    let start = end
        - bytes[..end]
            .iter()
            .rev()
            .take_while(|byte| is_identifier_byte(**byte) || **byte == b'.')
            .count();
    // `0..count` is a range, not a path.
    line.get(start..end)?.rsplit("..").next()
}

/// Whether `written`, used inside `namespace`, is how the compiler would find `full_name`.
pub(crate) fn blood_path_finds(namespace: &str, written: &str, full_name: &str) -> bool {
    let Some(prefix) = full_name.strip_suffix(written) else {
        return false;
    };
    prefix.is_empty()
        || prefix.strip_suffix('.').is_some_and(|prefix| {
            prefix == namespace
                // `Vec`, `Map` and other prelude types need no path, wherever `std` declares them.
                || (starts_uppercase(written) && (prefix == "std" || prefix.starts_with("std.")))
        })
}

/// Whether the identifier at the one-based `column` can refer to `target`, judged by what is
/// written around it.
pub(crate) fn blood_mention_can_mean(
    line: &str,
    column: usize,
    namespace: &str,
    target: &SymbolDefinition,
    target_full_name: &str,
    is_namespace: impl Fn(&str) -> bool,
) -> bool {
    if line.trim_start().starts_with("//") {
        return false;
    }
    let start = column - 1;
    let Some(written) = blood_path_at(line, start) else {
        return false;
    };
    let after = line[start + target.name.len()..].trim_start();
    if target.kind == SymbolKind::Module {
        return written == target.name && after.starts_with('.');
    }
    let has_owner = matches!(target.kind, SymbolKind::Method | SymbolKind::EnumCase);
    match written.rsplit_once('.') {
        // A name before a colon is a parameter, a field or a label.
        None => {
            !has_owner
                && !after.starts_with(':')
                && !line[..start].trim_end().ends_with("let")
                && blood_path_finds(namespace, written, target_full_name)
        }
        // `.Paid`, or a call on the value before the dot.
        Some(("", _)) => has_owner,
        Some((qualifier, _)) => {
            blood_path_finds(namespace, written, target_full_name)
                || (target.kind == SymbolKind::Method
                    && !starts_uppercase(qualifier.rsplit('.').next().unwrap_or(qualifier))
                    && !is_namespace(qualifier))
        }
    }
}

/// Impls of a trait or for a type, layers of a service, and for one operation of a trait or
/// service the members that carry it out.
pub(crate) fn blood_implementation_candidates<'a>(
    target_index: usize,
    symbols: &'a [SymbolDefinition],
    symbols_by_relative_path: &BTreeMap<String, Vec<usize>>,
    names_by_stable_id: &BTreeMap<String, String>,
    container_by_index: &[Option<usize>],
    read_source: impl Fn(&Path) -> Option<String>,
) -> Vec<ImplementationMatchCandidate<'a>> {
    let target = &symbols[target_index];
    let (implemented_index, operation) = match (target.kind, container_by_index[target_index]) {
        (SymbolKind::Method, Some(owner)) => (owner, Some(target.name.as_str())),
        _ => (target_index, None),
    };
    let implemented = &symbols[implemented_index];
    let implemented_kinds: &[SymbolKind] = if operation.is_some() {
        &[SymbolKind::Trait, SymbolKind::Interface]
    } else {
        &[
            SymbolKind::Trait,
            SymbolKind::Interface,
            SymbolKind::Struct,
            SymbolKind::Enum,
        ]
    };
    let Some(full_name) = names_by_stable_id
        .get(&implemented.stable_id)
        .filter(|_| implemented_kinds.contains(&implemented.kind))
    else {
        return Vec::new();
    };

    let mut candidates = Vec::new();
    for file_symbol_indices in symbols_by_relative_path.values() {
        let mut source = None;
        let mut implementing = HashSet::new();
        for (index, namespace) in namespace_by_symbol(symbols, file_symbol_indices) {
            let symbol = &symbols[index];
            let found = match symbol.kind {
                _ if symbol.language != SymbolLanguage::Blood => break,
                SymbolKind::Impl => {
                    impl_paths(&symbol.name).and_then(|(implemented_trait, implementing_type)| {
                        if blood_path_finds(namespace, implemented_trait, full_name) {
                            Some((implementing_type, "implements"))
                        } else {
                            blood_path_finds(namespace, implementing_type, full_name)
                                .then_some((symbol.name.as_str(), "implementation"))
                        }
                    })
                }
                SymbolKind::Class if implemented.kind == SymbolKind::Interface => source
                    .get_or_insert_with(|| read_source(&symbol.path).unwrap_or_default())
                    .get(symbol.span.start_byte..symbol.span.end_byte)
                    .is_some_and(|declaration| {
                        layer_services(declaration)
                            .any(|service| blood_path_finds(namespace, service, full_name))
                    })
                    .then_some((symbol.name.as_str(), "implements")),
                _ => None,
            };
            let member = operation.is_some_and(|operation| symbol.name == operation)
                && container_by_index[index].is_some_and(|owner| implementing.contains(&owner));
            if let Some((name, relation)) = found
                && operation.is_none()
            {
                candidates.push(implementation_candidate(symbol, name, relation));
            } else if found.is_some() {
                implementing.insert(index);
            } else if member {
                candidates.push(implementation_candidate(symbol, &symbol.name, "implements"));
            }
        }
    }
    candidates
}

fn implementation_candidate<'a>(
    source_symbol: &'a SymbolDefinition,
    name: &str,
    relation: &'static str,
) -> ImplementationMatchCandidate<'a> {
    ImplementationMatchCandidate {
        source_symbol,
        symbol: name.to_owned(),
        relation,
        fallback_reason: "precise_absent",
    }
}

/// The services in a header such as `layer Cached(ttl: u64): http.Lookup needs { .. }`.
fn layer_services(declaration: &str) -> impl Iterator<Item = &str> {
    let mut depth = 0i32;
    let services = declaration
        .find(|ch| {
            depth += i32::from(ch == '(') - i32::from(ch == ')');
            ch == ':' && depth == 0
        })
        .map_or("", |colon| &declaration[colon + 1..]);
    services
        .split('{')
        .next()
        .unwrap_or_default()
        .split(',')
        .map(|service| path_prefix(service.trim_start()))
}

/// The path a declaration writes after its keywords: `View.spring` in `pub fn View.spring<Msg>(`.
fn written_name(declaration: &str, name: &str) -> Option<String> {
    // A test has a title instead of a path. Its whole body would be searched in vain.
    if name.contains(' ') {
        return None;
    }
    declaration
        .split(|ch: char| !is_path_char(ch))
        .find(|word| {
            let last = word.rsplit('.').next().unwrap_or(word);
            last.strip_prefix("r#").unwrap_or(last) == name
        })
        .map(|word| word.replace("r#", ""))
}

/// The trait and type of an `impl` symbol, without their type arguments.
fn impl_paths(symbol_name: &str) -> Option<(&str, &str)> {
    let (implemented_trait, implementing_type) =
        symbol_name.strip_prefix("impl ")?.split_once(" for ")?;
    Some((
        path_prefix(implemented_trait),
        path_prefix(implementing_type),
    ))
}

fn path_prefix(text: &str) -> &str {
    text.split(|ch| !is_path_char(ch)).next().unwrap_or(text)
}

fn namespace_by_symbol<'a>(
    symbols: &'a [SymbolDefinition],
    file_symbol_indices: &'a [usize],
) -> impl Iterator<Item = (usize, &'a str)> {
    let mut namespace = "";
    file_symbol_indices.iter().filter_map(move |&index| {
        if symbols[index].kind == SymbolKind::Module {
            namespace = &symbols[index].name;
            return None;
        }
        Some((index, namespace))
    })
}

/// Kinds that can stand before the dot in `Owner.name`.
fn is_owner_kind(kind: SymbolKind) -> bool {
    matches!(
        kind,
        SymbolKind::Struct
            | SymbolKind::Enum
            | SymbolKind::Trait
            | SymbolKind::TypeAlias
            | SymbolKind::Interface
            | SymbolKind::Class
    )
}

fn starts_uppercase(text: &str) -> bool {
    text.starts_with(|first: char| first.is_ascii_uppercase())
}

fn is_path_char(ch: char) -> bool {
    ch.is_alphanumeric() || matches!(ch, '_' | '.' | '#')
}

fn is_identifier_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'#')
}
