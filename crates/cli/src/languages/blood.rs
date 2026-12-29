//! Blood language adapter: declarations, file roles, and the naming rules navigation relies on.
//!
//! Blood has no imports. A `namespace` line applies until the next one, and a method is declared
//! outside its type as `fn Type.name`, so neither can be read from how the syntax tree nests.

mod declarations;
mod resolver;
mod scip;
mod skeleton;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use frigg_syntax::Node;

use crate::indexer::{SourceSpan, SymbolDefinition, SymbolKind, SymbolsByName, source_span};

use super::registry::{SymbolLanguage, node_field_text};
use super::rust::ImplementationMatchCandidate;

pub(crate) use scip::Blood;
pub(crate) use skeleton::parse_blood_declarations;

pub(crate) fn is_blood_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("blood"))
}

/// Longest name of a namespace or declaration, in bytes. Every name contains that of its namespace,
/// so without a limit one long name can use up the memory. What has a longer name has no full name.
const MAX_NAME_BYTES: usize = 256;
/// How far in front of a mention its line and the type of its value are looked for, and how long
/// a line can be that tells the type. Hand-written code stays far below both.
const MAX_CONTEXT_BYTES: usize = 64 << 10;
const MAX_LINE_BYTES: usize = 4 << 10;

/// Declarations of one file that become symbols. A symbol takes hundreds of bytes in a server, and
/// `A,` in an enum already declares one. The resolver counts fields too, and takes a file with more
/// for one that nobody can read. Of 8,159 real files none has more than 1,816, or 2,506 with fields.
const MAX_DECLARATIONS: usize = 1 << 16;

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
    for node in parent.children() {
        if declarations.len() == MAX_DECLARATIONS {
            return;
        }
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
            let path = identifier_texts(source, node.children());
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
            let keyword = node
                .children()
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

    let mut path = identifier_texts(source, node.children_by_field_name("name"));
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
    if let Some(first) = node.children().find(|child| {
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
/// Follows `declared_binding` in `compiler/syntax/surface.blood` of the Blood compiler.
/// `file_symbol_indices` must be in source order. Namespaces, impls and tests have no such name.
pub(crate) fn blood_symbol_names(
    source: &str,
    symbols: &[SymbolDefinition],
    file_symbol_indices: &[usize],
) -> Vec<(usize, String)> {
    let mut lowercase_types = HashSet::new();
    for (index, namespace) in namespace_by_symbol(symbols, file_symbol_indices) {
        let symbol = &symbols[index];
        let is_short = symbol.name.len().max(namespace.len()) <= MAX_NAME_BYTES;
        if is_short && is_owner_kind(symbol.kind) && !starts_uppercase(&symbol.name) {
            lowercase_types.insert((namespace, symbol.name.as_str()));
        }
    }

    let mut names = Vec::new();
    let mut open_owners: Vec<(usize, Option<String>)> = Vec::new();
    for (index, namespace) in namespace_by_symbol(symbols, file_symbol_indices) {
        let symbol = &symbols[index];
        // `Pair.new` belongs to the namespace around it. `std.text.split` is already complete,
        // unless its owner is a lowercase type of this file, as in `fn point.new`.
        let full_name = |written: &str| {
            if written.len().max(namespace.len()) > MAX_NAME_BYTES {
                return None;
            }
            let is_complete = !starts_uppercase(written)
                && written
                    .rsplit_once('.')
                    .is_some_and(|(owner, _)| !lowercase_types.contains(&(namespace, owner)));
            Some(if is_complete || namespace.is_empty() {
                written.to_owned()
            } else {
                format!("{namespace}.{written}")
            })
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
            Some((_, owner)) => owner
                .as_ref()
                .filter(|owner| owner.len().max(written.len()) <= 2 * MAX_NAME_BYTES)
                .map(|owner| format!("{owner}.{written}")),
            None => full_name(&written),
        };
        if is_owner_kind(symbol.kind) {
            open_owners.push((symbol.span.end_byte, name.clone()));
        }
        names.extend(name.map(|name| (index, name)));
    }
    names
}

/// Fills in the containers that nesting cannot show: the type of `fn Type.name`, which may be
/// declared in another file, and the namespace of everything else.
pub(crate) fn assign_blood_containers(
    symbols: &[SymbolDefinition],
    symbols_by_relative_path: &BTreeMap<String, Vec<usize>>,
    full_names: &[Option<Box<str>>],
    container_by_index: &mut [Option<usize>],
) {
    let mut owners: HashMap<&str, usize> = HashMap::new();
    let mut owners_in_file: HashMap<(&Path, &str), usize> = HashMap::new();
    for (index, symbol) in symbols.iter().enumerate() {
        if symbol.language == SymbolLanguage::Blood
            && is_owner_kind(symbol.kind)
            && let Some(name) = full_names[index].as_deref()
        {
            owners.entry(name).or_insert(index);
            let in_file = (&*symbol.path, name);
            owners_in_file.entry(in_file).or_insert(index);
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
            let owner = full_names[index]
                .as_deref()
                .and_then(|name| name.rsplit_once('.'))
                .map(|(owner, _)| owner);
            container_by_index[index] = owner
                .and_then(|owner| {
                    let in_file = owners_in_file.get(&(&*symbol.path, owner));
                    in_file.or_else(|| owners.get(owner)).copied()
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
    symbols_by_name: SymbolsByName<'_>,
    full_names: &[Option<Box<str>>],
) -> Vec<(usize, BloodNameMatch)> {
    let query_lower = query.to_ascii_lowercase();
    let Some((_, leaf)) = query_lower.rsplit_once('.') else {
        return Vec::new();
    };
    let is_tail = |name: &str, tail: &str| {
        name.strip_suffix(tail)
            .is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
    };
    symbols_by_name
        .starting_with(leaf)
        .filter(|index| symbols[*index].language == SymbolLanguage::Blood)
        .filter_map(|index| {
            let symbol = &symbols[index];
            let name = full_names[index].as_deref()?;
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
///
/// Follows the lookup in `compiler/resolve/names.blood` of the Blood compiler.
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

/// The type that the source writes for the value in front of a method call. `before` ends at the
/// method's name.
///
/// The value is a literal, as in `Line { .. }.total()`, or a local. The type of a local follows the
/// colon of its parameter or `let`, or it builds the value, as in `Line { .. }` and `Line.new(..)`.
/// `None` means that no type is written, as for `let x = load()` or `load().total()`.
pub(crate) fn blood_receiver_type(before: &str) -> Option<&str> {
    let receiver = before.trim_end().strip_suffix('.')?.trim_end();
    let receiver =
        &receiver[receiver.ceil_char_boundary(receiver.len().saturating_sub(MAX_CONTEXT_BYTES))..];
    let written = if receiver.ends_with('}') {
        literal_type(receiver)
    } else {
        let start = receiver.trim_end_matches(is_path_char).len();
        local_type(&receiver[..start], &receiver[start..])
    }?;
    if written == "Self" {
        enclosing_type(before)
    } else {
        Some(written)
    }
}

/// `Line` for source that ends with the literal `Line { .. }`.
fn literal_type(source: &str) -> Option<&str> {
    let mut depth = 0i32;
    let (open, _) = source.char_indices().rev().find(|(_, ch)| {
        depth += i32::from(*ch == '}') - i32::from(*ch == '{');
        depth == 0
    })?;
    let head = source[..open].trim_end();
    let written = &head[head.trim_end_matches(is_path_char).len()..];
    starts_uppercase(last_segment(written)).then_some(written)
}

/// What `Self` means at the end of `before`: the type of the `impl` or `fn Type.name` around it.
fn enclosing_type(before: &str) -> Option<&str> {
    for line in before.lines().rev() {
        if line.starts_with("impl") {
            return line
                .split_once(" for ")
                .map(|(_, implementing_type)| path_prefix(implementing_type));
        }
        if !line.starts_with(' ')
            && let Some((_, declaration)) = line.split_once("fn ")
        {
            return path_prefix(declaration)
                .rsplit_once('.')
                .map(|(owner, _)| owner);
        }
        if line.starts_with('}') {
            return None;
        }
    }
    None
}

/// The type written for the local `name`, which is used right after `before`.
fn local_type<'a>(before: &'a str, name: &str) -> Option<&'a str> {
    if name.is_empty() || name.contains('.') {
        return None;
    }
    for line in before.lines().rev() {
        if line.len() > MAX_LINE_BYTES || line.trim_start().starts_with("//") {
            continue;
        }
        for (start, _) in line.rmatch_indices(name) {
            let (left, right) = (&line[..start], &line[start + name.len()..]);
            if left.ends_with(is_path_char) || right.starts_with(is_path_char) {
                continue;
            }
            let right = right.trim_start();
            let bound_by_let = opened_by(left, "let ", "=").map(|between| between.trim());
            if let Some(annotation) = right.strip_prefix(':') {
                // `Row { cell: cell }` has a colon too. Only a type starts with a capital letter.
                if let Some(written) = annotated_type(annotation) {
                    return Some(written);
                }
                if bound_by_let.is_some() {
                    return None;
                }
            } else if matches!(bound_by_let, Some("" | "mut")) {
                return right.strip_prefix('=').and_then(built_type);
            } else if bound_by_let.is_some()
                || opened_by(left, "for ", " in ").is_some()
                || opened_by(left, " is ", "&&").is_some_and(|between| !between.contains('{'))
                || right
                    .trim_start_matches(|ch| is_path_char(ch) || matches!(ch, ' ' | ',' | ')'))
                    .starts_with("=>")
            {
                return None;
            }
        }
        let starts_item = line.starts_with('}')
            || line.trim_start().starts_with("test ")
            || line
                .split_once("fn ")
                .is_some_and(|(left, _)| !left.ends_with(is_path_char));
        if starts_item {
            return None;
        }
    }
    None
}

/// The text after the last `opening` in `left`, unless `closing` comes after it.
fn opened_by<'a>(left: &'a str, opening: &str, closing: &str) -> Option<&'a str> {
    let (_, between) = left.rsplit_once(opening)?;
    (!between.contains(closing)).then_some(between)
}

fn annotated_type(annotation: &str) -> Option<&str> {
    let mut annotation = annotation.trim_start();
    while let Some(rest) = ["mut ", "move ", "view ", "linear "]
        .iter()
        .find_map(|modifier| annotation.strip_prefix(modifier))
    {
        annotation = rest.trim_start();
    }
    let mut depth = 0i32;
    let mut previous = ' ';
    let end = annotation
        .find(|ch| {
            let is_end = depth == 0 && matches!(ch, ',' | ')' | '=' | '{' | '}');
            depth += i32::from(matches!(ch, '<' | '(' | '['));
            depth -= i32::from(matches!(ch, ')' | ']') || (ch == '>' && previous != '-'));
            previous = ch;
            is_end
        })
        .unwrap_or(annotation.len());
    let (written, rest) = annotation.split_at(end);
    let first = path_prefix(written.trim_start_matches(['[', '(']));
    let is_value = rest.starts_with('{') || written[path_prefix(written).len()..].starts_with('(');
    (starts_uppercase(last_segment(first)) && !is_value).then_some(written)
}

fn built_type(value: &str) -> Option<&str> {
    let value = value.trim_start();
    let value = value.strip_prefix("move ").unwrap_or(value);
    let built = path_prefix(value);
    let arguments = value[built.len()..].trim_start_matches(|ch| !matches!(ch, '{' | '('));
    let written = match arguments.chars().next()? {
        '{' => built,
        // The language guide names constructors `new`, `open` and `from_*`.
        _ => {
            let (owner, function) = built.rsplit_once('.')?;
            ["new", "open", "from_"]
                .iter()
                .any(|prefix| function.starts_with(prefix))
                .then_some(owner)?
        }
    };
    let mut depth = 0i32;
    let after = arguments.find(|ch| {
        depth += i32::from(matches!(ch, '{' | '(')) - i32::from(matches!(ch, '}' | ')'));
        depth == 0
    });
    // `Line.new(..).total()` is not a line.
    let is_receiver = after.is_some_and(|end| arguments[end + 1..].trim_start().starts_with('.'));
    (starts_uppercase(last_segment(written)) && !is_receiver).then_some(written)
}

/// Whether the identifier at `offset` can refer to `target`, judged by what is written around it.
///
/// `stands_for_owner` tells whether a value of the type with this name can have the methods of the
/// target's owner, although the names differ.
pub(crate) fn blood_mention_can_mean(
    source: &str,
    offset: usize,
    namespace: &str,
    target: &SymbolDefinition,
    target_full_name: &str,
    is_namespace: impl Fn(&str) -> bool,
    stands_for_owner: impl Fn(&str) -> bool,
) -> bool {
    let near_start = source.ceil_char_boundary(offset.saturating_sub(MAX_LINE_BYTES));
    let near_end = source.floor_char_boundary(offset + target.name.len() + MAX_LINE_BYTES);
    let line_start = source[near_start..offset]
        .rfind('\n')
        .map_or(near_start, |newline| near_start + newline + 1);
    let line = source[line_start..near_end].lines().next();
    let line = line.unwrap_or_default();
    if line.trim_start().starts_with("//") {
        return false;
    }
    let start = offset - line_start;
    let Some(written) = blood_path_at(line, start) else {
        return false;
    };
    let after = line[start + target.name.len()..].trim_start();
    if target.kind == SymbolKind::Module {
        return written == target.name && after.starts_with('.');
    }
    let has_owner = matches!(target.kind, SymbolKind::Method | SymbolKind::EnumCase);
    let receiver_can_have_it = || {
        blood_receiver_type(&source[..offset]).is_none_or(|written_type| {
            let owner = target_full_name.rsplit('.').nth(1);
            written_type
                .split(|ch| !is_path_char(ch))
                .map(last_segment)
                .any(|name| Some(name) == owner || name == "Self" || stands_for_owner(name))
        })
    };
    match written.rsplit_once('.') {
        // A name before a colon is a parameter, a field or a label.
        None => {
            !has_owner
                && !after.starts_with(':')
                && !line[..start].trim_end().ends_with("let")
                && blood_path_finds(namespace, written, target_full_name)
        }
        // `.Paid`, or a call on the value before the dot.
        Some(("", _)) => {
            target.kind == SymbolKind::EnumCase
                || (target.kind == SymbolKind::Method && receiver_can_have_it())
        }
        Some((qualifier, _)) => {
            blood_path_finds(namespace, written, target_full_name)
                || (target.kind == SymbolKind::Method
                    && !starts_uppercase(last_segment(qualifier))
                    && !is_namespace(qualifier)
                    && receiver_can_have_it())
        }
    }
}

/// Impls of a trait or for a type, layers of a service, and for one operation of a trait or
/// service the members that carry it out.
pub(crate) fn blood_implementation_candidates<'a>(
    target_index: usize,
    symbols: &'a [SymbolDefinition],
    symbols_by_relative_path: &BTreeMap<String, Vec<usize>>,
    full_names: &[Option<Box<str>>],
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
    let Some(full_name) = full_names[implemented_index]
        .as_deref()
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
            let last = last_segment(word);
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

/// The dotted path that `text` starts with.
pub(crate) fn path_prefix(text: &str) -> &str {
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

fn last_segment(path: &str) -> &str {
    path.rsplit('.').next().unwrap_or(path)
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
