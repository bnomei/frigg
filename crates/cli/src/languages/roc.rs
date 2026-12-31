//! Roc type and value symbols. Standalone annotations cover platform implementations
//! and compiler-derived functions without duplicating explicit definitions.

use std::path::Path;

use frigg_syntax::Node;

use crate::indexer::{SourceSpan, SymbolKind};

use super::registry::{SymbolReader, node_field_text, node_name_text};

pub(crate) fn is_roc_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("roc"))
}

/// The grammar splits pre-`module` headers into separate top-level expressions.
pub(crate) fn legacy_roc_header(root: Node<'_>, source: &str) -> bool {
    let mut parts = root
        .named_children()
        .filter(|node| !matches!(node.kind(), "line_comment" | "doc_comment"))
        .map(|node| &source[node.byte_range()]);
    matches!(
        (parts.next(), parts.nth(1), parts.nth(1)),
        (Some("app"), Some("packages"), Some("imports"))
            | (Some("interface"), Some("exposes"), Some("imports"))
    )
}

/// A retry can mask `(item, _) <-` or parse `item <- f` as `item < -f`.
/// Only accept an indented binding and a spaced arrow immediately before the callee.
pub(crate) fn legacy_roc_backpass(prefix: &str) -> bool {
    let Some(left) = prefix.trim_end_matches([' ', '\t']).strip_suffix("<-") else {
        return false;
    };
    if !prefix.ends_with([' ', '\t'])
        || !left.starts_with([' ', '\t'])
        || !left.ends_with([' ', '\t'])
    {
        return false;
    }
    let binding = |name: &str| {
        name == "_"
            || name.starts_with(char::is_lowercase)
                && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    };
    let pattern = left.trim();
    binding(pattern)
        || pattern
            .strip_prefix('(')
            .and_then(|s| s.strip_suffix(')'))
            .is_some_and(|tuple| {
                tuple.contains(',') && tuple.split(',').map(str::trim).all(binding)
            })
}

/// Recovery can end a value at the first word of its indented body.
/// A dedent ends a local lambda before the enclosing function uses it.
/// Return true only if the value itself is a lambda, not a call taking one.
pub(crate) fn extend_roc_value(source: &str, name: &str, span: &mut SourceSpan) -> bool {
    let declaration = &source[span.start_byte..];
    let indent = span.start_column - 1;
    if indent > 0
        && (!source[span.start_byte - indent..span.start_byte]
            .trim()
            .is_empty()
            || !declaration
                .strip_prefix(name)
                .is_some_and(frigg_scip_roc::legacy_lambda))
    {
        return false;
    }
    let mut lines = declaration.lines();
    let Some((left, body)) = lines.next().and_then(|line| line.split_once('=')) else {
        return false;
    };
    let lambda = |line: &str| line.trim_start().starts_with('\\') && line.contains("->");
    let direct = lambda(body);
    let next = lines.next().unwrap_or_default();
    let next_lambda = next.starts_with([' ', '\t']) && lambda(next);
    if left.trim_end() != name || !(direct || next_lambda || body.trim().is_empty()) {
        return false;
    }
    let mut start = span.start_byte;
    for (index, line) in declaration.split('\n').enumerate() {
        let line_start = start;
        start += line.len() + 1;
        let line = line.trim_end();
        if line.is_empty() {
            continue;
        }
        if index > 0 && line.len() - line.trim_start_matches([' ', '\t']).len() <= indent {
            break;
        }
        if line_start + line.len() > span.end_byte {
            span.end_byte = line_start + line.len();
            span.end_line = span.start_line + index;
            span.end_column = line.len() + if index == 0 { span.start_column } else { 1 };
        }
    }
    direct || body.trim().is_empty() && next_lambda
}

pub(super) fn symbol_reader(kind: &str) -> Option<SymbolReader> {
    let reader: SymbolReader = match kind {
        "alias_type_def" | "nominal_type_def" | "opaque_type_def" | "where_alias_def" => {
            |source, node| roc_type_name(node, source).map(|name| (SymbolKind::TypeAlias, name))
        }
        "tag_type" => |source, node| {
            // Like the resolver, give each inline union its own tag declarations.
            let name = source.get(frigg_scip_roc::tag_name(node, source))?;
            (!name.is_empty()).then(|| (SymbolKind::EnumCase, name.to_owned()))
        },
        "value_declaration" | "decl_left" => |source, node| {
            let is_left = node.kind() == "decl_left";
            let declaration = if is_left { node.parent()? } else { node };
            if declaration.kind() != "value_declaration" {
                return None;
            }
            // Calls in a local initializer belong to the enclosing function.
            // Keep the binding in the outline, but span just its pattern.
            let kind = roc_value_kind(declaration, source);
            let local_binding = kind == SymbolKind::Const
                && declaration
                    .parent()
                    .is_some_and(|p| p.kind() == "body_expression");
            if is_left != local_binding {
                return None;
            }
            let name = source.get(roc_value_binding(node)?.byte_range())?;
            // `$n = 1` reassigns `var $n` rather than declaring a new symbol.
            (!name.is_empty() && !name.starts_with('$')).then(|| (kind, name.to_owned()))
        },
        "annotation_type_def" | "inferred_associated_annotation" => |source, node| {
            let written = node
                .named_children()
                .find(|child| child.kind() == "annotation_pre_colon")?;
            // Error recovery can put a type name in the value position.
            let name = node_name_text(written, source)
                .filter(|name| !name.starts_with(|first: char| first.is_uppercase()))?;
            let kind = match node.kind() == "annotation_type_def" && !is_function_type(node) {
                true => SymbolKind::Const,
                false => SymbolKind::Function,
            };
            is_without_value(node, source, &name).then_some((kind, name))
        },
        "var_declaration" => |source, node| {
            node_field_text(node, source, "name").map(|name| (roc_value_kind(node, source), name))
        },
        _ => return None,
    };
    Some(reader)
}

fn roc_type_name(node: Node<'_>, source: &str) -> Option<String> {
    node.children()
        .filter(|child| child.is_named() && child.kind() == "apply_type")
        .find_map(|child| {
            child
                .children()
                .filter(|grandchild| grandchild.is_named())
                .find(|grandchild| grandchild.kind() == "concrete_type")
                .and_then(|grandchild| grandchild.utf8_text(source.as_bytes()).ok())
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(ToOwned::to_owned)
        })
}

fn roc_value_kind(node: Node<'_>, source: &str) -> SymbolKind {
    let body = node.child_by_field_name("body");
    let body = body.and_then(|body| body.utf8_text(source.as_bytes()).ok());
    if body.is_some_and(|body| body.trim_start().starts_with('|'))
        || node.has_error()
            && node.start_position().column == 0
            && node.named_children().next().is_some_and(|left| {
                left.kind() == "decl_left"
                    && frigg_scip_roc::legacy_lambda(&source[left.end_byte()..])
            })
    {
        SymbolKind::Function
    } else {
        SymbolKind::Const
    }
}

fn is_function_type(annotation: Node<'_>) -> bool {
    annotation.named_children().any(|child| match child.kind() {
        "function_type" => true,
        "where_implements" => is_function_type(child),
        _ => false,
    })
}

/// Rejects partially parsed annotations and those followed by a definition of the same name.
fn is_without_value(annotation: Node<'_>, source: &str, name: &str) -> bool {
    let rest = source[annotation.end_byte()..].trim_start_matches([' ', '\t', '\r']);
    if !rest.is_empty() && !rest.starts_with(['\n', '#', '}']) {
        return false;
    }
    let mut rest = rest.trim_start();
    while rest.starts_with('#') {
        rest = rest
            .split_once('\n')
            .map_or("", |(_, rest)| rest.trim_start());
    }
    let rest = rest.strip_prefix("var ").unwrap_or(rest).trim_start();
    let value = rest.strip_prefix(name).map(str::trim_start);
    !value.is_some_and(|value| value.starts_with('=') && !value.starts_with("=="))
}

/// The first name that the pattern on the left declares.
pub(crate) fn roc_value_binding(node: Node<'_>) -> Option<Node<'_>> {
    let left = match node.kind() {
        "decl_left" => node,
        "value_declaration" => node
            .named_children()
            .find(|child| child.kind() == "decl_left")?,
        _ => return None,
    };
    left.descendants().find_map(|part| match part.kind() {
        "identifier_pattern" => part
            .named_children()
            .find(|child| child.kind() == "identifier"),
        // `{ name }` binds the field itself; `{ field: name }` binds the nested pattern.
        "record_field_pattern" => {
            let mut inside = part.named_children();
            inside.next().filter(|_| inside.next().is_none())
        }
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::{SymbolKind, symbol_reader};
    use frigg_syntax::Parser;

    #[test]
    fn indented_bindings_leave_calls_in_their_enclosing_function() {
        let source = concat!(
            "inspect = |cmd|\n",
            "    { kind, bindings } = Cmd.params(cmd)\n",
            "    kind_str = inspect_kind(kind)\n",
            "    more = List.map(bindings, |val| \"${inspect_binding(val)}\")\n",
            "    kind_str\n",
            "next = 1\n",
        );
        let tree = Parser::new(frigg_grammar_roc::LANGUAGE.into())
            .parse(source)
            .expect("Roc parse");
        let root = tree.root_node();
        assert!(!root.has_error());
        let symbols: Vec<_> = root
            .descendants()
            .filter_map(|node| {
                let (_, name) = symbol_reader(node.kind())?(source, node)?;
                Some((name, node.byte_range()))
            })
            .collect();
        for call in ["inspect_kind(", "inspect_binding("] {
            let at = source.find(call).expect("fixture calls both helpers");
            let owners = symbols.iter().filter(|(_, span)| span.contains(&at));
            assert_eq!(
                owners.map(|(name, _)| name.as_str()).collect::<Vec<_>>(),
                ["inspect"]
            );
        }
        assert!(
            symbols
                .iter()
                .any(|(name, span)| name == "kind_str" && &source[span.clone()] == "kind_str")
        );
        assert!(symbols.iter().any(|(name, _)| name == "next"));
    }

    #[test]
    fn roc_spaced_type_arguments_end_before_value_definitions() {
        let source = concat!(
            "module [Decode, expect1, command!, missing]\n",
            "Decode a err :=\n",
            "    List Str -> Result\n",
            "        (List (List U8) -> Result a [Missing Str]err)\n",
            "        [Missing Str]\n",
            "expect1 : Cmd Rows [], Pg.Decode a [Empty]err -> Cmd a [Empty, Missing Str]err\n",
            "expect1 = |cmd, decoder| cmd\n",
            "helper = decoder(Str.to_u8)\n",
            "command! : Cmd a err, Client => Result\n",
            "    a\n",
            "    [Failed err, Closed, Other _,]\n",
            "command! = |cmd, client| cmd\n",
        );
        let tree = Parser::new(frigg_grammar_roc::LANGUAGE.into())
            .parse(source)
            .expect("Roc parse");
        let root = tree.root_node();
        assert!(!root.has_error());
        // Only real declarations count: not exposure names or duplicate signatures.
        let symbols = root.descendants().filter_map(|node| {
            let (kind, name) = symbol_reader(node.kind())?(source, node)?;
            Some((kind, name, node.start_position().row + 1))
        });
        assert_eq!(
            symbols.collect::<Vec<_>>(),
            [
                (SymbolKind::TypeAlias, "Decode".to_owned(), 2),
                (SymbolKind::EnumCase, "Missing".to_owned(), 4),
                (SymbolKind::EnumCase, "Missing".to_owned(), 5),
                (SymbolKind::EnumCase, "Empty".to_owned(), 6),
                (SymbolKind::EnumCase, "Empty".to_owned(), 6),
                (SymbolKind::EnumCase, "Missing".to_owned(), 6),
                (SymbolKind::Function, "expect1".to_owned(), 7),
                (SymbolKind::Const, "helper".to_owned(), 8),
                (SymbolKind::EnumCase, "Failed".to_owned(), 11),
                (SymbolKind::EnumCase, "Closed".to_owned(), 11),
                (SymbolKind::EnumCase, "Other".to_owned(), 11),
                (SymbolKind::Function, "command!".to_owned(), 12),
            ]
        );
    }
}
