//! PHP outline symbols and namespace-aware graph evidence for navigation fallback.

use frigg_syntax::Node;

use crate::indexer::SymbolKind;

use super::registry::{SymbolReader, node_name_text};

#[path = "php/declarations.rs"]
mod declarations;
#[path = "php/evidence.rs"]
mod evidence;
#[path = "php/resolution.rs"]
mod resolution;

#[allow(unused_imports)]
pub(crate) use declarations::{
    PhpDeclarationRelation, declaration_relation_edges_for_relations,
    heuristic_implementation_candidates_for_target,
};
#[allow(unused_imports)]
pub(crate) use evidence::{
    PhpLiteralEvidence, PhpSourceEvidence, PhpTargetEvidence, PhpTargetEvidenceKind,
    PhpTypeEvidence, PhpTypeEvidenceKind, extract_source_evidence_from_source,
    extract_source_evidence_from_tree, resolve_target_evidence_edges,
};
#[allow(unused_imports)]
pub(crate) use resolution::{
    PhpNameResolutionContext, PhpSymbolLookup, php_class_like_name_candidates,
    php_name_resolution_context_for_namespace_node, php_name_resolution_context_from_root,
    php_relation_targets_symbol_name, resolve_php_declaration_relation_indices,
};

fn symbol_from_node(source: &str, node: Node<'_>) -> Option<(SymbolKind, String)> {
    symbol_reader(node.kind())?(source, node)
}

pub(super) fn symbol_reader(kind: &str) -> Option<SymbolReader> {
    let reader: SymbolReader = match kind {
        "namespace_definition" => {
            |source, node| node_name_text(node, source).map(|name| (SymbolKind::Module, name))
        }
        "function_definition" => {
            |source, node| node_name_text(node, source).map(|name| (SymbolKind::Function, name))
        }
        "class_declaration" => {
            |source, node| node_name_text(node, source).map(|name| (SymbolKind::Class, name))
        }
        "interface_declaration" => {
            |source, node| node_name_text(node, source).map(|name| (SymbolKind::Interface, name))
        }
        "trait_declaration" => {
            |source, node| node_name_text(node, source).map(|name| (SymbolKind::PhpTrait, name))
        }
        "enum_declaration" => {
            |source, node| node_name_text(node, source).map(|name| (SymbolKind::PhpEnum, name))
        }
        "enum_case" => {
            |source, node| node_name_text(node, source).map(|name| (SymbolKind::EnumCase, name))
        }
        "method_declaration" => {
            |source, node| node_name_text(node, source).map(|name| (SymbolKind::Method, name))
        }
        "property_element" => {
            |source, node| node_name_text(node, source).map(|name| (SymbolKind::Property, name))
        }
        "property_promotion_parameter" => |source, node| {
            // The grammar accepts promotion syntax in any formal parameter list.
            let method = node.parent()?.parent()?;
            if method.kind() != "method_declaration"
                || !node_name_text(method, source)?.eq_ignore_ascii_case("__construct")
            {
                return None;
            }
            let name = node.child_by_field_name("name")?;
            let variable = match name.kind() {
                "variable_name" => name,
                "by_ref" => name
                    .named_children()
                    .find(|child| child.kind() == "variable_name")?,
                _ => return None,
            };
            let name = variable.utf8_text(source.as_bytes()).ok()?;
            Some((SymbolKind::Property, name.to_owned()))
        },
        "const_element" => {
            |source, node| node_name_text(node, source).map(|name| (SymbolKind::Constant, name))
        }
        _ => return None,
    };
    Some(reader)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use crate::indexer::{SymbolKind, extract_symbols_from_source};
    use crate::languages::SymbolLanguage;

    #[test]
    fn php_outline_qualifies_promoted_properties_by_class() {
        let path = Path::new("src/Filters.php");
        let source = r#"<?php
namespace App;
readonly class Filters {
    public function __construct(
        string $ordinary,
        private bool $userBookmarked = false,
    ) {}
    public function update(private bool $invalid) {}
}
class Other {
    public function __construct(public bool &$userBookmarked) {}
}"#;
        let symbols = extract_symbols_from_source(SymbolLanguage::Php, path, source)
            .expect("php source should extract symbols");
        let evidence = super::extract_source_evidence_from_source(path, source, &symbols)
            .expect("php source should extract evidence");
        let properties = symbols
            .iter()
            .filter(|symbol| symbol.kind == SymbolKind::Property)
            .map(|symbol| {
                let canonical = &evidence.canonical_names_by_stable_id[&symbol.stable_id];
                (symbol.name.as_str(), symbol.line, canonical.as_str())
            })
            .collect::<Vec<_>>();
        assert_eq!(
            properties,
            [
                ("$userBookmarked", 6, r"App\Filters::$userBookmarked"),
                ("$userBookmarked", 11, r"App\Other::$userBookmarked"),
            ]
        );
    }
}
