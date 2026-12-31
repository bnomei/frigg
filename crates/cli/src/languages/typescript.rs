//! TypeScript and TSX outlines include named functions at any depth so calls belong to
//! their innermost function. Other variable bindings must be at module scope.

use std::path::Path;

use frigg_syntax::Node;

use crate::indexer::SymbolKind;

use super::registry::{SymbolReader, node_name_text};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum VariableDeclarationKind {
    Const,
    Let,
    Var,
}

pub(crate) fn is_typescript_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            ["ts", "tsx", "mts", "cts"]
                .iter()
                .any(|suffix| extension.eq_ignore_ascii_case(suffix))
        })
}

pub(crate) fn is_tsx_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("tsx"))
}

pub(super) fn symbol_reader(kind: &str) -> Option<SymbolReader> {
    let reader: SymbolReader = match kind {
        "internal_module" | "module" => {
            |source, node| normalized_name_text(node, source).map(|name| (SymbolKind::Module, name))
        }
        "abstract_class_declaration" | "class_declaration" => {
            |source, node| normalized_name_text(node, source).map(|name| (SymbolKind::Class, name))
        }
        "interface_declaration" => |source, node| {
            normalized_name_text(node, source).map(|name| (SymbolKind::Interface, name))
        },
        "enum_declaration" => {
            |source, node| normalized_name_text(node, source).map(|name| (SymbolKind::Enum, name))
        }
        "enum_assignment" => |source, node| {
            normalized_name_text(node, source).map(|name| (SymbolKind::EnumCase, name))
        },
        // Without an initializer the name itself is a direct child of the enum body.
        "property_identifier" | "string" => |source, node| {
            if node.parent()?.kind() != "enum_body" {
                return None;
            }
            normalize_name(node.utf8_text(source.as_bytes()).ok()?)
                .map(|name| (SymbolKind::EnumCase, name))
        },
        "type_alias_declaration" => |source, node| {
            normalized_name_text(node, source).map(|name| (SymbolKind::TypeAlias, name))
        },
        "function_declaration" | "generator_function_declaration" => |source, node| {
            normalized_name_text(node, source).map(|name| (SymbolKind::Function, name))
        },
        "function_expression" | "generator_function" => |source, node| {
            let name = node.child_by_field_name("name")?;
            if has_function_binding(source, node) {
                return None;
            }
            Some((
                SymbolKind::Function,
                source.get(name.byte_range())?.to_owned(),
            ))
        },
        "method_definition" | "method_signature" | "abstract_method_signature" => |source, node| {
            let raw = node_name_text(node, source)?;
            let name = if is_well_known_symbol(&raw) {
                raw
            } else {
                normalize_name(&raw)?
            };
            Some((SymbolKind::Method, name))
        },
        "public_field_definition" | "property_signature" => |source, node| {
            normalized_name_text(node, source).map(|name| (SymbolKind::Property, name))
        },
        "identifier" => parameter_property,
        "pair" => |source, node| {
            let value = node.child_by_field_name("value")?;
            if !matches!(value.kind(), "arrow_function" | "function_expression") {
                return None;
            }
            let key = node.child_by_field_name("key")?;
            let name = normalize_name(source.get(key.byte_range())?)?;
            Some((SymbolKind::Function, name))
        },
        "assignment_expression" => |source, node| {
            let function = node.child_by_field_name("right")?;
            if !matches!(function.kind(), "arrow_function" | "function_expression") {
                return None;
            }
            let left = node.child_by_field_name("left")?;
            let name = match left.kind() {
                "member_expression" => left.child_by_field_name("property")?,
                "identifier" => left,
                _ => return None,
            };
            Some((
                SymbolKind::Function,
                name.utf8_text(source.as_bytes()).ok()?.to_owned(),
            ))
        },
        "variable_declarator" => variable_declarator_symbol,
        _ => return None,
    };
    Some(reader)
}

/// Keep SCIP's bracketed spelling for well-known symbol methods. Computed
/// object keys with arrow values are still anonymous callbacks, not methods.
pub(crate) fn is_well_known_symbol(name: &str) -> bool {
    matches!(
        name,
        "[Symbol.asyncDispose]"
            | "[Symbol.asyncIterator]"
            | "[Symbol.dispose]"
            | "[Symbol.hasInstance]"
            | "[Symbol.isConcatSpreadable]"
            | "[Symbol.iterator]"
            | "[Symbol.match]"
            | "[Symbol.matchAll]"
            | "[Symbol.replace]"
            | "[Symbol.search]"
            | "[Symbol.species]"
            | "[Symbol.split]"
            | "[Symbol.toPrimitive]"
            | "[Symbol.toStringTag]"
            | "[Symbol.unscopables]"
    )
}

/// An unnamed expression can still have an outline identity through its binding.
pub(crate) fn is_anonymous_callback(source: &str, function: Node<'_>) -> bool {
    function.child_by_field_name("name").is_none() && !has_function_binding(source, function)
}

fn has_function_binding(source: &str, function: Node<'_>) -> bool {
    let Some(mut binding) = function.parent() else {
        return false;
    };
    // Only the first argument can be the bound function of a wrapper like useCallback.
    if binding.kind() == "arguments"
        && binding.named_children().find(|arg| !arg.is_extra()) == Some(function)
        && let Some(declaration) = binding.parent().and_then(|call| call.parent())
        && declaration.kind() == "variable_declarator"
    {
        binding = declaration;
    }
    matches!(
        symbol_reader(binding.kind()).and_then(|read| read(source, binding)),
        Some((SymbolKind::Function | SymbolKind::Property, _))
    )
}

// Read the binding itself so the outline spans the name, not the modifier or initializer.
fn parameter_property(source: &str, node: Node<'_>) -> Option<(SymbolKind, String)> {
    if node.field_name() != Some("pattern") || node.is_missing() {
        return None;
    }
    let parameter = node.parent()?;
    if !matches!(
        parameter.kind(),
        "required_parameter" | "optional_parameter"
    ) || !parameter.children().any(|child| {
        matches!(
            child.kind(),
            "accessibility_modifier" | "readonly" | "override_modifier"
        )
    }) {
        return None;
    }
    let parameters = parameter.parent()?;
    let method = parameters.parent()?;
    if parameters.kind() != "formal_parameters"
        || method.kind() != "method_definition"
        || method.parent()?.kind() != "class_body"
        || source.get(method.child_by_field_name("name")?.byte_range())? != "constructor"
    {
        return None;
    }
    Some((
        SymbolKind::Property,
        source.get(node.byte_range())?.to_owned(),
    ))
}

fn variable_declarator_symbol(source: &str, node: Node<'_>) -> Option<(SymbolKind, String)> {
    let name_node = node.child_by_field_name("name")?;
    if name_node.kind() != "identifier" {
        return None;
    }
    let name = name_node.utf8_text(source.as_bytes()).ok()?.trim();
    if name.is_empty() {
        return None;
    }

    let value = node.child_by_field_name("value");
    // Unlike useMemo, useCallback returns the function itself, so the binding owns its body.
    let function = if let Some(call) = value
        && call.kind() == "call_expression"
        && let Some(callee) = call.child_by_field_name("function")
        && matches!(
            source.get(callee.byte_range()),
            Some("useCallback" | "React.useCallback")
        )
        && let Some(args) = call.child_by_field_name("arguments")
    {
        args.named_children().find(|arg| !arg.is_extra())
    } else {
        value
    };
    if let Some(expr) = function
        && matches!(expr.kind(), "arrow_function" | "function_expression")
    {
        return Some((SymbolKind::Function, name.to_owned()));
    }
    if !is_supported_module_scope_variable(node) {
        return None;
    }
    let kind = match value.map(|value| value.kind()) {
        Some("class") => SymbolKind::Class,
        _ => match variable_declaration_kind(source, node) {
            Some(VariableDeclarationKind::Const) => SymbolKind::Const,
            Some(VariableDeclarationKind::Let | VariableDeclarationKind::Var)
                if node.parent()?.parent()?.kind() == "ambient_declaration" =>
            {
                SymbolKind::Variable
            }
            Some(VariableDeclarationKind::Let | VariableDeclarationKind::Var) | None => {
                return None;
            }
        },
    };

    Some((kind, name.to_owned()))
}

fn variable_declaration_kind(source: &str, node: Node<'_>) -> Option<VariableDeclarationKind> {
    let declaration = node.parent()?;
    let text = declaration.utf8_text(source.as_bytes()).ok()?.trim_start();
    if text.starts_with("const ") {
        return Some(VariableDeclarationKind::Const);
    }
    if text.starts_with("let ") {
        return Some(VariableDeclarationKind::Let);
    }
    if text.starts_with("var ") {
        return Some(VariableDeclarationKind::Var);
    }
    None
}

fn is_supported_module_scope_variable(node: Node<'_>) -> bool {
    let declaration = match node.parent() {
        Some(parent)
            if matches!(
                parent.kind(),
                "lexical_declaration" | "variable_declaration"
            ) =>
        {
            parent
        }
        _ => return false,
    };

    let Some(mut container) = declaration.parent() else {
        return false;
    };
    while matches!(container.kind(), "export_statement" | "ambient_declaration") {
        let Some(parent) = container.parent() else {
            return false;
        };
        container = parent;
    }

    match container.kind() {
        "program" | "module" | "internal_module" => true,
        "statement_block" => container
            .parent()
            .is_some_and(|parent| matches!(parent.kind(), "module" | "internal_module")),
        _ => false,
    }
}

fn normalized_name_text(node: Node<'_>, source: &str) -> Option<String> {
    let raw = node_name_text(node, source)?;
    normalize_name(&raw)
}

fn normalize_name(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.starts_with('[') {
        return None;
    }

    for quote in ['"', '\'', '`'] {
        if trimmed.starts_with(quote) && trimmed.ends_with(quote) && trimmed.len() >= 2 {
            let inner = trimmed.trim_matches(quote).trim();
            return (!inner.is_empty()).then(|| inner.to_owned());
        }
    }

    Some(trimmed.to_owned())
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use crate::indexer::{SymbolKind, SymbolLanguage, extract_symbols_from_source};

    #[test]
    fn typescript_enum_cases_include_bare_and_assigned_names_only() {
        let source = r#"export enum WebhookEvent {
  Pending, 'in-progress',
  Retry = WebhookEvent.Pending + 1,
  MONITOR_CHECK_COMPLETED = "monitor.check.completed",
}
type Payload = { [WebhookEvent.MONITOR_CHECK_COMPLETED]: string };"#;
        for path in ["events.ts", "events.tsx"] {
            let symbols =
                extract_symbols_from_source(SymbolLanguage::TypeScript, Path::new(path), source)
                    .expect("TypeScript outline");
            let cases = symbols
                .iter()
                .filter(|symbol| symbol.kind == SymbolKind::EnumCase)
                .map(|symbol| (symbol.name.as_str(), symbol.line, symbol.span.start_column))
                .collect::<Vec<_>>();
            assert_eq!(
                cases,
                [
                    ("Pending", 2, 3),
                    ("in-progress", 2, 12),
                    ("Retry", 3, 3),
                    ("MONITOR_CHECK_COMPLETED", 4, 3),
                ]
            );
        }
    }
}
