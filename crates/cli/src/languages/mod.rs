//! Language adapters for symbol extraction, navigation and graph evidence.
//! Use [`supported_language_for_path`] to check a tool's capability before selecting a parser.

mod blade;
pub(crate) mod blade_query;
mod blood;
mod go;
mod goose;
mod java;
mod kotlin;
mod lua;
mod nim;
mod php;
mod python;
mod rattle;
mod registry;
mod resolvers;
mod roc;
mod rust;
mod typescript;

#[allow(unused_imports)]
pub(crate) use blade::{
    BladeRelationEvidence, BladeRelationKind, BladeSourceEvidence, FLUX_REGISTRY_VERSION,
    FluxComponentHint, collect_symbols_from_source as collect_blade_symbols_from_source,
    extract_source_evidence_from_source as extract_blade_source_evidence_from_source,
    resolve_relation_evidence_edges as resolve_blade_relation_evidence_edges,
};
pub(crate) use blood::{
    BloodNameMatch, assign_blood_containers, blood_declarations, blood_export_alias,
    blood_implementation_candidates, blood_mention_can_mean, blood_namespace_at,
    blood_native_alias, blood_path_at, blood_receiver_type, blood_symbol_names,
    blood_symbols_named, is_blood_manifest_path, is_blood_path, is_blood_test_path,
    parse_blood_declarations, path_prefix as blood_path_prefix,
};
pub(crate) use goose::{
    GooseImport, GooseImports, GooseReferences, GooseSymbols, assign_goose_containers,
    goose_declarations, goose_imports, goose_signature_suffixes, goose_symbol_names,
    goose_symbols_at, is_goose_path, is_goose_test_path, scoped_symbols_named,
};
pub(crate) use kotlin::kotlin_local_function_name;
pub(crate) use lua::is_called as lua_is_called;
#[allow(unused_imports)]
pub(crate) use php::{
    PhpDeclarationRelation, PhpLiteralEvidence, PhpSourceEvidence, PhpSymbolLookup,
    PhpTargetEvidence, PhpTargetEvidenceKind, PhpTypeEvidence, PhpTypeEvidenceKind,
    declaration_relation_edges_for_relations as php_declaration_relation_edges_for_relations,
    extract_source_evidence_from_source as extract_php_source_evidence_from_source,
    extract_source_evidence_from_tree as extract_php_source_evidence_from_tree,
    heuristic_implementation_candidates_for_target as php_heuristic_implementation_candidates_for_target,
    php_relation_targets_symbol_name, resolve_php_declaration_relation_indices,
    resolve_target_evidence_edges as resolve_php_target_evidence_edges,
};
pub(crate) use rattle::{is_rattle_test_path, rattle_program_names, rattle_symbol_names};
pub(crate) use registry::{
    HeuristicImplementationStrategy, LanguageCapability, LanguageSupportCapability, SymbolLanguage,
    heuristic_implementation_strategy, parse_supported_language, parser_for_path,
    semantic_chunk_language_for_path, supported_language_for_path, symbol_readers,
    tree_sitter_language_for_path,
};
pub(crate) use resolvers::{
    RESOLVERS, ReadText, Resolver, resolver_for, resolver_named, resolver_of_outside_name,
    resolver_of_symbol,
};
pub(crate) use roc::{
    extend_roc_lambda, legacy_roc_backpass, legacy_roc_header, roc_value_binding,
};
#[allow(unused_imports)]
pub(crate) use rust::{
    ImplementationMatchCandidate, RustEnclosingSymbolContext, RustExternalModule,
    RustImplementationFact, RustIndexedSourceAnalysis, RustNavigationQueryHint, RustSelf,
    RustSymbolContext, analyze_indexed_source as analyze_rust_indexed_source,
    enclosing_symbol_context as rust_enclosing_symbol_context,
    heuristic_implementation_candidates as heuristic_rust_implementation_candidates,
    impl_type_of_member as rust_impl_type_of_member,
    implementation_candidates_from_facts as rust_implementation_candidates_from_facts,
    is_member_of_type as is_member_of_rust_type, name_after_keyword as rust_name_after_keyword,
    navigation_query_hint_from_source as rust_navigation_query_hint_from_source,
    parse_impl_signature as parse_rust_impl_signature,
    relative_path_module_segments as rust_relative_path_module_segments, self_at as rust_self_at,
    source_suffix_looks_like_call as rust_source_suffix_looks_like_call,
    whole_item_macro as rust_whole_item_macro,
};
pub(crate) use typescript::{
    is_anonymous_callback as typescript_is_anonymous_callback, is_tsx_path,
    is_well_known_symbol as typescript_is_well_known_symbol,
};

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::blade::{blade_component_name_for_path, blade_view_name_for_path};
    use super::php::php_class_like_name_candidates;
    use super::php::{PhpNameResolutionContext, php_name_resolution_context_from_root};
    use super::registry::LanguageCapabilityTier;
    use super::{
        HeuristicImplementationStrategy, LanguageCapability, LanguageSupportCapability,
        SymbolLanguage, heuristic_implementation_strategy, parse_supported_language,
        semantic_chunk_language_for_path, supported_language_for_path,
    };
    use frigg_syntax::Parser;

    #[test]
    fn capability_parsing_uses_shared_alias_table() {
        assert_eq!(
            parse_supported_language("rs", LanguageCapability::DocumentSymbols),
            Some(SymbolLanguage::Rust)
        );
        assert_eq!(
            parse_supported_language("php", LanguageCapability::StructuralSearch),
            Some(SymbolLanguage::Php)
        );
        assert_eq!(
            parse_supported_language("blade", LanguageCapability::SymbolCorpus),
            Some(SymbolLanguage::Blade)
        );
        assert_eq!(
            parse_supported_language("ts", LanguageCapability::SymbolCorpus),
            Some(SymbolLanguage::TypeScript)
        );
        assert_eq!(
            parse_supported_language("tsx", LanguageCapability::StructuralSearch),
            Some(SymbolLanguage::TypeScript)
        );
        assert_eq!(
            parse_supported_language("py", LanguageCapability::DocumentSymbols),
            Some(SymbolLanguage::Python)
        );
        assert_eq!(
            parse_supported_language("go", LanguageCapability::StructuralSearch),
            Some(SymbolLanguage::Go)
        );
        assert_eq!(
            parse_supported_language("kt", LanguageCapability::SymbolCorpus),
            Some(SymbolLanguage::Kotlin)
        );
        assert_eq!(
            parse_supported_language("lua", LanguageCapability::DocumentSymbols),
            Some(SymbolLanguage::Lua)
        );
        assert_eq!(
            parse_supported_language("roc", LanguageCapability::SymbolCorpus),
            Some(SymbolLanguage::Roc)
        );
        assert_eq!(
            parse_supported_language("nim", LanguageCapability::DocumentSymbols),
            Some(SymbolLanguage::Nim)
        );
        assert_eq!(
            parse_supported_language("golang", LanguageCapability::SymbolCorpus),
            Some(SymbolLanguage::Go)
        );
        assert_eq!(
            parse_supported_language("java", LanguageCapability::SymbolCorpus),
            Some(SymbolLanguage::Java)
        );
        assert_eq!(
            parse_supported_language("javascript", LanguageCapability::SymbolCorpus),
            None
        );
    }

    #[test]
    fn path_support_filters_use_capability_tables() {
        assert_eq!(
            supported_language_for_path(Path::new("src/lib.rs"), LanguageCapability::SymbolCorpus),
            Some(SymbolLanguage::Rust)
        );
        assert_eq!(
            supported_language_for_path(
                Path::new("src/server.php"),
                LanguageCapability::DocumentSymbols
            ),
            Some(SymbolLanguage::Php)
        );
        assert_eq!(
            supported_language_for_path(
                Path::new("resources/views/welcome.blade.php"),
                LanguageCapability::StructuralSearch
            ),
            Some(SymbolLanguage::Blade)
        );
        assert_eq!(
            supported_language_for_path(Path::new("src/app.ts"), LanguageCapability::SymbolCorpus),
            Some(SymbolLanguage::TypeScript)
        );
        assert_eq!(
            supported_language_for_path(
                Path::new("src/app.tsx"),
                LanguageCapability::StructuralSearch
            ),
            Some(SymbolLanguage::TypeScript)
        );
        assert_eq!(
            supported_language_for_path(
                Path::new("server/main.py"),
                LanguageCapability::DocumentSymbols
            ),
            Some(SymbolLanguage::Python)
        );
        assert_eq!(
            supported_language_for_path(Path::new("cmd/main.go"), LanguageCapability::SymbolCorpus),
            Some(SymbolLanguage::Go)
        );
        assert_eq!(
            supported_language_for_path(
                Path::new("app/main.kts"),
                LanguageCapability::StructuralSearch
            ),
            Some(SymbolLanguage::Kotlin)
        );
        assert_eq!(
            supported_language_for_path(
                Path::new("app/Main.java"),
                LanguageCapability::DocumentSymbols
            ),
            Some(SymbolLanguage::Java)
        );
        assert_eq!(
            supported_language_for_path(
                Path::new("scripts/init.lua"),
                LanguageCapability::DocumentSymbols
            ),
            Some(SymbolLanguage::Lua)
        );
        assert_eq!(
            supported_language_for_path(
                Path::new("src/Main.roc"),
                LanguageCapability::StructuralSearch
            ),
            Some(SymbolLanguage::Roc)
        );
        assert_eq!(
            supported_language_for_path(
                Path::new("tools/config.nims"),
                LanguageCapability::DocumentSymbols
            ),
            Some(SymbolLanguage::Nim)
        );
        for capability in [
            LanguageCapability::DocumentSymbols,
            LanguageCapability::StructuralSearch,
            LanguageCapability::SymbolCorpus,
            LanguageCapability::SourceFilter,
        ] {
            assert_eq!(
                supported_language_for_path(Path::new("cart/line.blood"), capability),
                Some(SymbolLanguage::Blood)
            );
            assert_eq!(
                supported_language_for_path(Path::new("cart/line.goose"), capability),
                Some(SymbolLanguage::Goose)
            );
        }
    }

    #[test]
    fn capability_tiers_distinguish_core_and_optional_accelerators() {
        assert_eq!(
            SymbolLanguage::Rust.capability_tier(LanguageSupportCapability::DocumentSymbols),
            LanguageCapabilityTier::Core
        );
        assert_eq!(
            SymbolLanguage::Rust.capability_tier(LanguageSupportCapability::PreciseArtifactAssist),
            LanguageCapabilityTier::OptionalAccelerator
        );
        assert_eq!(
            SymbolLanguage::Blade.capability_tier(LanguageSupportCapability::SemanticChunking),
            LanguageCapabilityTier::OptionalAccelerator
        );
        assert_eq!(
            SymbolLanguage::TypeScript.capability_tier(LanguageSupportCapability::SemanticChunking),
            LanguageCapabilityTier::Unsupported
        );
    }

    #[test]
    fn semantic_chunk_language_labels_follow_the_registry() {
        assert_eq!(
            semantic_chunk_language_for_path(Path::new("src/lib.rs")),
            Some("rust")
        );
        assert_eq!(
            semantic_chunk_language_for_path(Path::new("resources/views/welcome.blade.php")),
            Some("blade")
        );
        assert_eq!(
            semantic_chunk_language_for_path(Path::new("src/app.tsx")),
            None
        );
        assert_eq!(
            semantic_chunk_language_for_path(Path::new("app/main.py")),
            None
        );
        assert_eq!(
            semantic_chunk_language_for_path(Path::new("cmd/main.go")),
            None
        );
        assert_eq!(
            semantic_chunk_language_for_path(Path::new("app/main.kts")),
            None
        );
        assert_eq!(
            semantic_chunk_language_for_path(Path::new("app/Main.java")),
            None
        );
        assert_eq!(
            semantic_chunk_language_for_path(Path::new("scripts/init.lua")),
            None
        );
        assert_eq!(
            semantic_chunk_language_for_path(Path::new("src/Main.roc")),
            None
        );
        assert_eq!(
            semantic_chunk_language_for_path(Path::new("tools/config.nims")),
            None
        );
        assert_eq!(
            semantic_chunk_language_for_path(Path::new("cart/line.blood")),
            Some("blood")
        );
        assert_eq!(
            semantic_chunk_language_for_path(Path::new("cart/line.goose")),
            Some("goose")
        );
        assert_eq!(
            semantic_chunk_language_for_path(Path::new("guides/overview.md")),
            Some("markdown")
        );
    }

    #[test]
    fn heuristic_implementation_dispatch_stays_centralized() {
        assert_eq!(
            heuristic_implementation_strategy(SymbolLanguage::Rust),
            Some(HeuristicImplementationStrategy::RustImplBlocks)
        );
        assert_eq!(
            heuristic_implementation_strategy(SymbolLanguage::Php),
            Some(HeuristicImplementationStrategy::PhpDeclarationRelations)
        );
        assert_eq!(
            heuristic_implementation_strategy(SymbolLanguage::Blade),
            None
        );
        assert_eq!(
            heuristic_implementation_strategy(SymbolLanguage::TypeScript),
            None
        );
        assert_eq!(
            heuristic_implementation_strategy(SymbolLanguage::Python),
            None
        );
        assert_eq!(heuristic_implementation_strategy(SymbolLanguage::Go), None);
        assert_eq!(
            heuristic_implementation_strategy(SymbolLanguage::Kotlin),
            None
        );
        assert_eq!(
            heuristic_implementation_strategy(SymbolLanguage::Java),
            None
        );
        assert_eq!(heuristic_implementation_strategy(SymbolLanguage::Lua), None);
        assert_eq!(heuristic_implementation_strategy(SymbolLanguage::Roc), None);
        assert_eq!(heuristic_implementation_strategy(SymbolLanguage::Nim), None);
        assert_eq!(
            heuristic_implementation_strategy(SymbolLanguage::Goose),
            None
        );
        assert_eq!(
            heuristic_implementation_strategy(SymbolLanguage::Blood),
            Some(HeuristicImplementationStrategy::BloodImplsAndLayers)
        );
    }

    #[test]
    fn blade_path_helpers_normalize_view_and_component_names() {
        assert_eq!(
            blade_view_name_for_path(Path::new("resources/views/dashboard/index.blade.php")),
            Some("dashboard.index".to_owned())
        );
        assert_eq!(
            blade_component_name_for_path(Path::new(
                "resources/views/components/forms/input.blade.php"
            )),
            Some("forms.input".to_owned())
        );
    }

    #[test]
    fn php_name_resolution_context_resolves_aliases_grouped_imports_and_namespace_relative_names() {
        let source = "<?php\n\
            namespace App\\Http\\Controllers;\n\
            use App\\Contracts\\Handler as ContractHandler;\n\
            use App\\Support\\{Mailer, Logger as ActivityLogger};\n";
        let mut parser = Parser::new(frigg_grammar_php::LANGUAGE.into());
        let tree = parser.parse(source).expect("php source should parse");
        let context = php_name_resolution_context_from_root(source, tree.root_node());

        assert_eq!(
            context,
            PhpNameResolutionContext {
                namespace: Some("App\\Http\\Controllers".to_owned()),
                class_like_aliases: [
                    (
                        "contracthandler".to_owned(),
                        "App\\Contracts\\Handler".to_owned(),
                    ),
                    ("mailer".to_owned(), "App\\Support\\Mailer".to_owned()),
                    (
                        "activitylogger".to_owned(),
                        "App\\Support\\Logger".to_owned(),
                    ),
                ]
                .into_iter()
                .collect(),
            }
        );
        assert_eq!(
            context.resolve_class_like_name("ContractHandler", None),
            Some("App\\Contracts\\Handler".to_owned())
        );
        assert_eq!(
            context.resolve_class_like_name("Mailer", None),
            Some("App\\Support\\Mailer".to_owned())
        );
        assert_eq!(
            context.resolve_class_like_name("namespace\\Responder", None),
            Some("App\\Http\\Controllers\\Responder".to_owned())
        );
        assert_eq!(
            php_class_like_name_candidates(Some(&context), "ActivityLogger", None),
            vec![
                "App\\Support\\Logger".to_owned(),
                "ActivityLogger".to_owned()
            ]
        );
    }
}
