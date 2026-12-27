//! Shared language registry and parser pooling for Tree-sitter-backed features.
//!
//! Parsers are reused per thread and language key to reduce repeated setup cost on indexing and
//! structural navigation hot paths, while the pool stays bounded so long-lived servers do not
//! retain unbounded idle parser state.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ops::{Deref, DerefMut};
use std::path::Path;

use serde::{Deserialize, Serialize};
use tree_sitter::{Node, Parser};

use crate::domain::{FriggError, FriggResult};
use crate::indexer::SymbolKind;
use crate::vendor_grammars::{
    tree_sitter_blood, tree_sitter_kotlin, tree_sitter_nim, tree_sitter_roc,
};

use super::{blade, blood, go, java, kotlin, lua, nim, php, python, roc, rust, typescript};

#[allow(dead_code)]
const _: &str = tree_sitter_nim::NODE_TYPES;
#[allow(dead_code)]
const _: &str = tree_sitter_roc::NODE_TYPES;
#[allow(dead_code)]
const _: &str = tree_sitter_java::NODE_TYPES;

const DOCUMENT_SYMBOLS_LANGUAGES: &[SymbolLanguage] = &[
    SymbolLanguage::Rust,
    SymbolLanguage::Php,
    SymbolLanguage::Blade,
    SymbolLanguage::TypeScript,
    SymbolLanguage::Python,
    SymbolLanguage::Go,
    SymbolLanguage::Kotlin,
    SymbolLanguage::Java,
    SymbolLanguage::Lua,
    SymbolLanguage::Roc,
    SymbolLanguage::Nim,
    SymbolLanguage::Blood,
];
const DOCUMENT_SYMBOLS_EXTENSIONS: &[&str] = &[
    ".rs",
    ".php",
    ".blade.php",
    ".ts",
    ".tsx",
    ".py",
    ".go",
    ".kt",
    ".kts",
    ".java",
    ".lua",
    ".roc",
    ".nim",
    ".nims",
    ".blood",
];
const STRUCTURAL_SEARCH_LANGUAGES: &[SymbolLanguage] = &[
    SymbolLanguage::Rust,
    SymbolLanguage::Php,
    SymbolLanguage::Blade,
    SymbolLanguage::TypeScript,
    SymbolLanguage::Python,
    SymbolLanguage::Go,
    SymbolLanguage::Kotlin,
    SymbolLanguage::Java,
    SymbolLanguage::Lua,
    SymbolLanguage::Roc,
    SymbolLanguage::Nim,
    SymbolLanguage::Blood,
];
const STRUCTURAL_SEARCH_EXTENSIONS: &[&str] = &[
    ".rs",
    ".php",
    ".blade.php",
    ".ts",
    ".tsx",
    ".py",
    ".go",
    ".kt",
    ".kts",
    ".java",
    ".lua",
    ".roc",
    ".nim",
    ".nims",
    ".blood",
];
const SYMBOL_CORPUS_LANGUAGES: &[SymbolLanguage] = &[
    SymbolLanguage::Rust,
    SymbolLanguage::Php,
    SymbolLanguage::Blade,
    SymbolLanguage::TypeScript,
    SymbolLanguage::Python,
    SymbolLanguage::Go,
    SymbolLanguage::Kotlin,
    SymbolLanguage::Java,
    SymbolLanguage::Lua,
    SymbolLanguage::Roc,
    SymbolLanguage::Nim,
    SymbolLanguage::Blood,
];
const SYMBOL_CORPUS_EXTENSIONS: &[&str] = &[
    ".rs",
    ".php",
    ".blade.php",
    ".ts",
    ".tsx",
    ".py",
    ".go",
    ".kt",
    ".kts",
    ".java",
    ".lua",
    ".roc",
    ".nim",
    ".nims",
    ".blood",
];
const SOURCE_FILTER_VALUES: &[&str] = &[
    "rust",
    "rs",
    "php",
    "blade",
    "typescript",
    "ts",
    "tsx",
    "python",
    "py",
    "go",
    "golang",
    "kotlin",
    "kt",
    "kts",
    "java",
    "lua",
    "roc",
    "nim",
    "nims",
    "blood",
];
const CANONICAL_LANGUAGE_NAMES: &[&str] = &[
    "rust",
    "php",
    "blade",
    "typescript",
    "python",
    "go",
    "kotlin",
    "java",
    "lua",
    "roc",
    "nim",
    "blood",
];

thread_local! {
    static PARSER_POOL: RefCell<BTreeMap<ParserPoolKey, Vec<Parser>>> = const { RefCell::new(BTreeMap::new()) };
}

const PARSER_POOL_MAX_IDLE_PER_KEY: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum ParserPoolKey {
    Rust,
    Php,
    TypeScript,
    Tsx,
    Python,
    Go,
    Kotlin,
    Java,
    Lua,
    Roc,
    Nim,
    Blood,
}

impl ParserPoolKey {
    /// Fails for Blade, which Frigg parses without Tree-sitter.
    fn for_language(language: SymbolLanguage) -> FriggResult<Self> {
        Ok(match language {
            SymbolLanguage::Rust => Self::Rust,
            SymbolLanguage::Php => Self::Php,
            SymbolLanguage::TypeScript => Self::TypeScript,
            SymbolLanguage::Python => Self::Python,
            SymbolLanguage::Go => Self::Go,
            SymbolLanguage::Kotlin => Self::Kotlin,
            SymbolLanguage::Java => Self::Java,
            SymbolLanguage::Lua => Self::Lua,
            SymbolLanguage::Roc => Self::Roc,
            SymbolLanguage::Nim => Self::Nim,
            SymbolLanguage::Blood => Self::Blood,
            SymbolLanguage::Blade => {
                return Err(FriggError::Internal(
                    "blade has no tree-sitter grammar".to_owned(),
                ));
            }
        })
    }

    fn for_path(language: SymbolLanguage, path: &Path) -> FriggResult<Self> {
        match language {
            SymbolLanguage::TypeScript if typescript::is_tsx_path(path) => Ok(Self::Tsx),
            _ => Self::for_language(language),
        }
    }

    fn tree_sitter_language(self) -> tree_sitter::Language {
        match self {
            Self::Rust => tree_sitter_rust::LANGUAGE.into(),
            Self::Php => tree_sitter_php::LANGUAGE_PHP.into(),
            Self::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
            Self::Tsx => tree_sitter_typescript::LANGUAGE_TSX.into(),
            Self::Python => tree_sitter_python::LANGUAGE.into(),
            Self::Go => tree_sitter_go::LANGUAGE.into(),
            Self::Kotlin => tree_sitter_kotlin::LANGUAGE.into(),
            Self::Java => tree_sitter_java::LANGUAGE.into(),
            Self::Lua => tree_sitter_lua::LANGUAGE.into(),
            Self::Roc => tree_sitter_roc::LANGUAGE.into(),
            Self::Nim => tree_sitter_nim::LANGUAGE.into(),
            Self::Blood => tree_sitter_blood::LANGUAGE.into(),
        }
    }
}

/// Thread-local tree-sitter parser lease that returns the parser to the idle pool on drop.
pub(crate) struct PooledParser {
    key: ParserPoolKey,
    parser: Option<Parser>,
}

impl Deref for PooledParser {
    type Target = Parser;

    fn deref(&self) -> &Self::Target {
        self.parser
            .as_ref()
            .expect("pooled parser should be present while borrowed")
    }
}

impl DerefMut for PooledParser {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.parser
            .as_mut()
            .expect("pooled parser should be present while mutably borrowed")
    }
}

impl Drop for PooledParser {
    fn drop(&mut self) {
        let Some(mut parser) = self.parser.take() else {
            return;
        };
        parser.reset();
        PARSER_POOL.with(|pool| {
            let mut pool = pool.borrow_mut();
            let entry = pool.entry(self.key).or_default();
            if entry.len() < PARSER_POOL_MAX_IDLE_PER_KEY {
                entry.push(parser);
            }
        });
    }
}

/// Feature surface used to decide which languages participate in a Tree-sitter-backed tool path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LanguageCapability {
    DocumentSymbols,
    StructuralSearch,
    SymbolCorpus,
    SourceFilter,
}

impl LanguageCapability {
    pub(crate) fn supported_languages(self) -> &'static [SymbolLanguage] {
        match self {
            LanguageCapability::DocumentSymbols => DOCUMENT_SYMBOLS_LANGUAGES,
            LanguageCapability::StructuralSearch => STRUCTURAL_SEARCH_LANGUAGES,
            LanguageCapability::SymbolCorpus => SYMBOL_CORPUS_LANGUAGES,
            LanguageCapability::SourceFilter => DOCUMENT_SYMBOLS_LANGUAGES,
        }
    }

    pub(crate) fn supported_language_names(self) -> &'static [&'static str] {
        match self {
            LanguageCapability::DocumentSymbols
            | LanguageCapability::StructuralSearch
            | LanguageCapability::SymbolCorpus
            | LanguageCapability::SourceFilter => CANONICAL_LANGUAGE_NAMES,
        }
    }

    pub(crate) fn supported_extensions(self) -> &'static [&'static str] {
        match self {
            LanguageCapability::DocumentSymbols => DOCUMENT_SYMBOLS_EXTENSIONS,
            LanguageCapability::StructuralSearch => STRUCTURAL_SEARCH_EXTENSIONS,
            LanguageCapability::SymbolCorpus => SYMBOL_CORPUS_EXTENSIONS,
            LanguageCapability::SourceFilter => DOCUMENT_SYMBOLS_EXTENSIONS,
        }
    }

    pub(crate) fn unsupported_file_message(self, tool_name: &str) -> String {
        format!(
            "{tool_name} only supports {} files",
            supported_language_label(self)
        )
    }
}

/// Operator-facing support tier for a language/capability pair (core, optional, unsupported).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LanguageCapabilityTier {
    Core,
    OptionalAccelerator,
    Unsupported,
}

impl LanguageCapabilityTier {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Core => "core",
            Self::OptionalAccelerator => "optional_accelerator",
            Self::Unsupported => "unsupported",
        }
    }
}

/// Broader capability matrix entry used when reporting language support tiers to operators.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LanguageSupportCapability {
    DocumentSymbols,
    StructuralSearch,
    SymbolCorpus,
    SourceFilter,
    Navigation,
    PreciseArtifactAssist,
    SemanticChunking,
}

impl LanguageSupportCapability {
    pub(crate) const ALL: [Self; 7] = [
        Self::DocumentSymbols,
        Self::StructuralSearch,
        Self::SymbolCorpus,
        Self::SourceFilter,
        Self::Navigation,
        Self::PreciseArtifactAssist,
        Self::SemanticChunking,
    ];

    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::DocumentSymbols => "document_symbols",
            Self::StructuralSearch => "structural_search",
            Self::SymbolCorpus => "symbol_corpus",
            Self::SourceFilter => "source_filter",
            Self::Navigation => "navigation",
            Self::PreciseArtifactAssist => "precise_artifact_assist",
            Self::SemanticChunking => "semantic_chunking",
        }
    }
}

/// Canonical language key used by symbol extraction, structural search, and semantic chunk routing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SymbolLanguage {
    Rust,
    Php,
    Blade,
    #[serde(rename = "typescript")]
    TypeScript,
    Python,
    Go,
    Kotlin,
    Java,
    Lua,
    Roc,
    Nim,
    Blood,
}

impl SymbolLanguage {
    pub(crate) const ALL: [Self; 12] = [
        Self::Rust,
        Self::Php,
        Self::Blade,
        Self::TypeScript,
        Self::Python,
        Self::Go,
        Self::Kotlin,
        Self::Java,
        Self::Lua,
        Self::Roc,
        Self::Nim,
        Self::Blood,
    ];

    /// Resolves the language adapter key from a repository-relative file path.
    pub fn from_path(path: &Path) -> Option<Self> {
        if blade::is_blade_path(path) {
            return Some(Self::Blade);
        }
        if typescript::is_typescript_path(path) {
            return Some(Self::TypeScript);
        }
        if python::is_python_path(path) {
            return Some(Self::Python);
        }
        if go::is_go_path(path) {
            return Some(Self::Go);
        }
        if kotlin::is_kotlin_path(path) {
            return Some(Self::Kotlin);
        }
        if java::is_java_path(path) {
            return Some(Self::Java);
        }
        if lua::is_lua_path(path) {
            return Some(Self::Lua);
        }
        if roc::is_roc_path(path) {
            return Some(Self::Roc);
        }
        if nim::is_nim_path(path) {
            return Some(Self::Nim);
        }
        if blood::is_blood_path(path) {
            return Some(Self::Blood);
        }
        match path.extension().and_then(|extension| extension.to_str()) {
            Some("rs") => Some(Self::Rust),
            Some("php") => Some(Self::Php),
            _ => None,
        }
    }

    /// Parses user-facing language aliases such as `ts`, `py`, or `blade`.
    pub fn parse_alias(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "rust" | "rs" => Some(Self::Rust),
            "php" => Some(Self::Php),
            "blade" => Some(Self::Blade),
            "typescript" | "ts" | "tsx" => Some(Self::TypeScript),
            "python" | "py" => Some(Self::Python),
            "go" | "golang" => Some(Self::Go),
            "kotlin" | "kt" | "kts" => Some(Self::Kotlin),
            "java" => Some(Self::Java),
            "lua" => Some(Self::Lua),
            "roc" => Some(Self::Roc),
            "nim" | "nims" => Some(Self::Nim),
            "blood" => Some(Self::Blood),
            _ => None,
        }
    }

    /// Canonical lowercase language key used in filters, diagnostics, and storage partitions.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Rust => "rust",
            Self::Php => "php",
            Self::Blade => "blade",
            Self::TypeScript => "typescript",
            Self::Python => "python",
            Self::Go => "go",
            Self::Kotlin => "kotlin",
            Self::Java => "java",
            Self::Lua => "lua",
            Self::Roc => "roc",
            Self::Nim => "nim",
            Self::Blood => "blood",
        }
    }

    pub(crate) fn display_name(self) -> &'static str {
        match self {
            Self::Rust => "Rust",
            Self::Php => "PHP",
            Self::Blade => "Blade",
            Self::TypeScript => "TypeScript / TSX",
            Self::Python => "Python",
            Self::Go => "Go",
            Self::Kotlin => "Kotlin / KTS",
            Self::Java => "Java",
            Self::Lua => "Lua",
            Self::Roc => "Roc",
            Self::Nim => "Nim",
            Self::Blood => "Blood",
        }
    }

    /// Returns whether this language key matches the path's extension or special filename rules.
    pub fn matches_path(self, path: &Path) -> bool {
        Self::from_path(path) == Some(self)
    }

    pub(crate) fn supported_search_filter_values() -> &'static [&'static str] {
        SOURCE_FILTER_VALUES
    }

    pub(crate) fn supports(self, capability: LanguageCapability) -> bool {
        match capability {
            LanguageCapability::DocumentSymbols => DOCUMENT_SYMBOLS_LANGUAGES.contains(&self),
            LanguageCapability::StructuralSearch => STRUCTURAL_SEARCH_LANGUAGES.contains(&self),
            LanguageCapability::SymbolCorpus => SYMBOL_CORPUS_LANGUAGES.contains(&self),
            LanguageCapability::SourceFilter => DOCUMENT_SYMBOLS_LANGUAGES.contains(&self),
        }
    }

    pub(crate) const fn supports_semantic_chunking(self) -> bool {
        matches!(self, Self::Rust | Self::Php | Self::Blade | Self::Blood)
    }

    pub(crate) fn capability_tier(
        self,
        capability: LanguageSupportCapability,
    ) -> LanguageCapabilityTier {
        match capability {
            LanguageSupportCapability::DocumentSymbols => {
                if self.supports(LanguageCapability::DocumentSymbols) {
                    LanguageCapabilityTier::Core
                } else {
                    LanguageCapabilityTier::Unsupported
                }
            }
            LanguageSupportCapability::StructuralSearch => {
                if self.supports(LanguageCapability::StructuralSearch) {
                    LanguageCapabilityTier::Core
                } else {
                    LanguageCapabilityTier::Unsupported
                }
            }
            LanguageSupportCapability::SymbolCorpus => {
                if self.supports(LanguageCapability::SymbolCorpus) {
                    LanguageCapabilityTier::Core
                } else {
                    LanguageCapabilityTier::Unsupported
                }
            }
            LanguageSupportCapability::SourceFilter => {
                if self.supports(LanguageCapability::SourceFilter) {
                    LanguageCapabilityTier::Core
                } else {
                    LanguageCapabilityTier::Unsupported
                }
            }
            LanguageSupportCapability::Navigation => {
                if self.supports(LanguageCapability::SymbolCorpus) {
                    LanguageCapabilityTier::Core
                } else {
                    LanguageCapabilityTier::Unsupported
                }
            }
            LanguageSupportCapability::PreciseArtifactAssist => {
                if self.supports(LanguageCapability::SymbolCorpus) {
                    LanguageCapabilityTier::OptionalAccelerator
                } else {
                    LanguageCapabilityTier::Unsupported
                }
            }
            LanguageSupportCapability::SemanticChunking => {
                if self.supports_semantic_chunking() {
                    LanguageCapabilityTier::OptionalAccelerator
                } else {
                    LanguageCapabilityTier::Unsupported
                }
            }
        }
    }
}

fn supported_language_label(capability: LanguageCapability) -> String {
    let labels = capability
        .supported_languages()
        .iter()
        .copied()
        .map(SymbolLanguage::display_name)
        .collect::<Vec<_>>();
    match labels.as_slice() {
        [] => "no".to_owned(),
        [only] => only.to_string(),
        [rest @ .., last] => format!("{}, and {}", rest.join(", "), last),
    }
}

/// Parses a language alias and checks support for the requested Tree-sitter capability.
pub(crate) fn parse_supported_language(
    raw: &str,
    capability: LanguageCapability,
) -> Option<SymbolLanguage> {
    let language = SymbolLanguage::parse_alias(raw)?;
    language.supports(capability).then_some(language)
}

pub(crate) fn supported_language_for_path(
    path: &Path,
    capability: LanguageCapability,
) -> Option<SymbolLanguage> {
    let language = SymbolLanguage::from_path(path)?;
    language.supports(capability).then_some(language)
}

/// Maps a manifest path to the semantic chunk language label used by embedding refresh.
pub(crate) fn semantic_chunk_language_for_path(path: &Path) -> Option<&'static str> {
    if blade::is_blade_path(path) {
        return Some(SymbolLanguage::Blade.as_str());
    }

    let extension = path.extension().and_then(|extension| extension.to_str())?;
    if extension.eq_ignore_ascii_case("rs") {
        return Some(SymbolLanguage::Rust.as_str());
    }
    if extension.eq_ignore_ascii_case("php") {
        return Some(SymbolLanguage::Php.as_str());
    }
    if blood::is_blood_path(path) {
        return Some(SymbolLanguage::Blood.as_str());
    }
    if extension.eq_ignore_ascii_case("md") || extension.eq_ignore_ascii_case("markdown") {
        return Some("markdown");
    }
    if extension.eq_ignore_ascii_case("json") {
        return Some("json");
    }
    if extension.eq_ignore_ascii_case("toml") {
        return Some("toml");
    }
    if extension.eq_ignore_ascii_case("txt") {
        return Some("text");
    }
    if extension.eq_ignore_ascii_case("yaml") || extension.eq_ignore_ascii_case("yml") {
        return Some("yaml");
    }
    None
}

/// Language-specific strategy for resolving heuristic implementation candidates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HeuristicImplementationStrategy {
    RustImplBlocks,
    PhpDeclarationRelations,
    BloodImplsAndLayers,
}

/// Returns the heuristic implementation strategy supported by a language, if any.
pub(crate) fn heuristic_implementation_strategy(
    language: SymbolLanguage,
) -> Option<HeuristicImplementationStrategy> {
    match language {
        SymbolLanguage::Rust => Some(HeuristicImplementationStrategy::RustImplBlocks),
        SymbolLanguage::Php => Some(HeuristicImplementationStrategy::PhpDeclarationRelations),
        SymbolLanguage::Blood => Some(HeuristicImplementationStrategy::BloodImplsAndLayers),
        SymbolLanguage::Blade
        | SymbolLanguage::TypeScript
        | SymbolLanguage::Python
        | SymbolLanguage::Go
        | SymbolLanguage::Kotlin
        | SymbolLanguage::Java
        | SymbolLanguage::Lua
        | SymbolLanguage::Roc
        | SymbolLanguage::Nim => None,
    }
}

pub(crate) fn tree_sitter_language_for_path(
    language: SymbolLanguage,
    path: &Path,
) -> FriggResult<tree_sitter::Language> {
    ParserPoolKey::for_path(language, path).map(ParserPoolKey::tree_sitter_language)
}

pub(crate) fn parser_for_language(language: SymbolLanguage) -> FriggResult<PooledParser> {
    parser_for_tree_sitter_language(ParserPoolKey::for_language(language)?, language)
}

/// Borrows a pooled Tree-sitter parser configured for the language and path-specific grammar variant.
pub(crate) fn parser_for_path(language: SymbolLanguage, path: &Path) -> FriggResult<PooledParser> {
    parser_for_tree_sitter_language(ParserPoolKey::for_path(language, path)?, language)
}

fn parser_for_tree_sitter_language(
    key: ParserPoolKey,
    language: SymbolLanguage,
) -> FriggResult<PooledParser> {
    if let Some(mut parser) = PARSER_POOL.with(|pool| {
        pool.borrow_mut()
            .get_mut(&key)
            .and_then(|parsers| parsers.pop())
    }) {
        parser.reset();
        return Ok(PooledParser {
            key,
            parser: Some(parser),
        });
    }

    let mut parser = Parser::new();
    parser
        .set_language(&key.tree_sitter_language())
        .map_err(|err| {
            FriggError::Internal(format!(
                "failed to configure tree-sitter parser for {}: {err}",
                language.as_str()
            ))
        })?;
    Ok(PooledParser {
        key,
        parser: Some(parser),
    })
}

/// Extracts a normalized symbol kind and name from one Tree-sitter node when the adapter recognizes it.
pub(crate) fn symbol_from_node(
    language: SymbolLanguage,
    source: &str,
    node: Node<'_>,
) -> Option<(SymbolKind, String)> {
    match language {
        SymbolLanguage::Rust => rust::symbol_from_node(source, node),
        SymbolLanguage::Php => php::symbol_from_node(source, node),
        SymbolLanguage::TypeScript => typescript::symbol_from_node(source, node),
        SymbolLanguage::Python => python::symbol_from_node(source, node),
        SymbolLanguage::Go => go::symbol_from_node(source, node),
        SymbolLanguage::Kotlin => kotlin::symbol_from_node(source, node),
        SymbolLanguage::Java => java::symbol_from_node(source, node),
        SymbolLanguage::Lua => lua::symbol_from_node(source, node),
        SymbolLanguage::Roc => roc::symbol_from_node(source, node),
        SymbolLanguage::Nim => nim::symbol_from_node(source, node),
        // Both collect whole files, because one node is not enough to name a declaration.
        SymbolLanguage::Blade | SymbolLanguage::Blood => None,
    }
}

pub(super) fn node_name_text(node: Node<'_>, source: &str) -> Option<String> {
    node_field_text(node, source, "name").or_else(|| {
        let mut cursor = node.walk();
        node.children(&mut cursor)
            .filter(|child| child.is_named())
            .find(|child| {
                matches!(
                    child.kind(),
                    "name"
                        | "identifier"
                        | "variable_name"
                        | "type_identifier"
                        | "field_identifier"
                        | "simple_identifier"
                        | "package_identifier"
                        | "exported_symbol"
                )
            })
            .and_then(|child| child.utf8_text(source.as_bytes()).ok())
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(ToOwned::to_owned)
    })
}

pub(super) fn node_field_text(node: Node<'_>, source: &str, field_name: &str) -> Option<String> {
    node.child_by_field_name(field_name).and_then(|field_node| {
        field_node
            .utf8_text(source.as_bytes())
            .ok()
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(ToOwned::to_owned)
    })
}

#[cfg(test)]
mod tests {
    use super::{SymbolLanguage, parser_for_path};
    use crate::domain::FriggError;
    use std::path::Path;

    #[test]
    fn pooled_parser_handles_tsx_path_sensitive_grammar() {
        let path = Path::new("component.tsx");
        let source = "export const Button = () => <button>ok</button>;";
        let mut parser = parser_for_path(SymbolLanguage::TypeScript, path)
            .expect("tsx pooled parser should resolve");
        let tree = parser
            .parse(source, None)
            .expect("tsx pooled parser should parse jsx");
        assert_eq!(tree.root_node().kind(), "program");
    }

    #[test]
    fn pooled_parser_reuses_language_configuration_across_calls() {
        let path = Path::new("module.rs");
        let source = "pub fn handle_checkout_request() {}";

        for _ in 0..3 {
            let mut parser =
                parser_for_path(SymbolLanguage::Rust, path).expect("rust parser should resolve");
            let tree = parser.parse(source, None).ok_or_else(|| {
                FriggError::Internal("pooled parser should parse repeatedly".to_owned())
            });
            assert!(tree.is_ok());
        }
    }
}
