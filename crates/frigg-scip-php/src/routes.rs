//! Source fallback for Laravel named routes when no route index is available.

use crate::lower::{literal, literal_place};
use crate::names::Imports;
use crate::syntax::{Kind, NodeExt, parse};
use crate::templates::values;
use crate::types::class_name;

/// Find `Route` chains defining the full route name `wanted` in a PHP file or snippet.
/// Literal `name` and `as` group prefixes contribute to the name, not URI prefixes.
/// A dynamic group name excludes its nested routes. Each byte offset points just
/// inside the opening quote of the leaf name in `source`.
pub fn route_definition_offsets(source: &str, wanted: &str) -> Vec<usize> {
    if !source.contains("name") {
        return Vec::new();
    }
    // Accept PHP snippets as well as complete route files, retaining original byte offsets.
    let text = if source.contains("<?") {
        source
    } else {
        &format!("<?php {source}")
    };
    let Some(tree) = parse(text) else {
        return Vec::new();
    };
    let mut imports = Imports::default();
    let mut matches = Vec::new();
    let mut groups = Vec::<(usize, Option<&str>)>::new();
    for node in tree.root_node().descendants() {
        match node.k() {
            Kind::NamespaceDefinition => {
                imports = Imports::new(node.field("name"), text);
                continue;
            }
            Kind::NamespaceUse => {
                imports.add(node, text, |_| {});
                continue;
            }
            Kind::MemberCall | Kind::ScopedCall => {}
            _ => continue,
        }
        // Visit each fluent chain once, before its arguments and nested closures.
        if node
            .parent()
            .is_some_and(|parent| parent.k() == Kind::MemberCall)
        {
            continue;
        }
        while groups
            .last()
            .is_some_and(|(end, _)| *end <= node.start_byte())
        {
            groups.pop();
        }
        let Some(rest) = groups.last().map_or(Some(wanted), |(_, rest)| *rest) else {
            continue;
        };
        let mut call = node;
        let mut name = None;
        let mut group = None;
        while matches!(call.k(), Kind::MemberCall | Kind::ScopedCall) {
            let method = call.field("name").map(|name| name.text(text));
            let args = || values(call.field("arguments"));
            match method {
                Some("name" | "as") => {
                    name = Some(args().next().and_then(|arg| {
                        Some((literal(arg, text)?, literal_place(arg).start as usize))
                    }));
                }
                Some("group") => group = Some(args().collect::<Vec<_>>()),
                _ => {}
            }
            let Some(receiver) = call.field("object") else {
                break;
            };
            call = receiver;
        }
        let Some(scope) = call
            .field("scope")
            .and_then(|scope| imports.class(scope.text(text)))
        else {
            continue;
        };
        if scope != class_name("Route")
            && scope != class_name("Illuminate\\Support\\Facades\\Route")
        {
            continue;
        }
        if let Some(args) = group {
            // `Route::group(['as' => 'admin.'], ...)` can also supply the name prefix.
            let remaining = match (&args[..], name) {
                ([_], Some(Some((prefix, _)))) => rest.strip_prefix(prefix.as_ref()),
                ([_], None) => Some(rest),
                ([options, _], None) if options.k() == Kind::ArrayCreation => options
                    .parts()
                    .into_iter()
                    .try_fold(rest, |remaining, entry| {
                        let parts = entry.parts();
                        let [key, value] = parts[..] else { return None };
                        if literal(key, text)? == "as" {
                            rest.strip_prefix(literal(value, text)?.as_ref())
                        } else {
                            Some(remaining)
                        }
                    }),
                _ => None,
            };
            groups.push((node.end_byte(), remaining));
        } else if let Some(Some((leaf, offset))) = name
            && leaf == rest
            && node.k() == Kind::MemberCall
        {
            matches.push(offset - (text.len() - source.len()));
        }
    }
    matches
}
