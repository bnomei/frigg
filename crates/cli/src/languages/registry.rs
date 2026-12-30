//! Language capabilities, path-specific grammars and symbol readers.
//! Each thread caches only the last returned Tree-sitter parser to reuse buffers
//! across files without retaining a full set of buffers per language.

use std::cell::Cell;
use std::ops::{Deref, DerefMut};
use std::path::Path;
use std::sync::OnceLock;

use frigg_syntax::{KindTable, Node, Parser};
use serde::{Deserialize, Serialize};

use crate::domain::{FriggError, FriggResult};
use crate::indexer::SymbolKind;

use super::{
    blade, blood, go, goose, java, kotlin, lua, nim, php, python, rattle, roc, rust, typescript,
};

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
    SymbolLanguage::Goose,
    SymbolLanguage::Rattle,
];
const DOCUMENT_SYMBOLS_EXTENSIONS: &[&str] = &[
    ".rs",
    ".php",
    ".blade.php",
    ".ts",
    ".tsx",
    ".mts",
    ".cts",
    ".py",
    ".pyi",
    ".go",
    ".kt",
    ".kts",
    ".java",
    ".lua",
    ".roc",
    ".nim",
    ".nims",
    ".blood",
    ".goose",
    ".rt",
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
    SymbolLanguage::Goose,
    SymbolLanguage::Rattle,
];
const STRUCTURAL_SEARCH_EXTENSIONS: &[&str] = &[
    ".rs",
    ".php",
    ".blade.php",
    ".ts",
    ".tsx",
    ".mts",
    ".cts",
    ".py",
    ".pyi",
    ".go",
    ".kt",
    ".kts",
    ".java",
    ".lua",
    ".roc",
    ".nim",
    ".nims",
    ".blood",
    ".goose",
    ".rt",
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
    SymbolLanguage::Goose,
    SymbolLanguage::Rattle,
];
const SYMBOL_CORPUS_EXTENSIONS: &[&str] = &[
    ".rs",
    ".php",
    ".blade.php",
    ".ts",
    ".tsx",
    ".mts",
    ".cts",
    ".py",
    ".pyi",
    ".go",
    ".kt",
    ".kts",
    ".java",
    ".lua",
    ".roc",
    ".nim",
    ".nims",
    ".blood",
    ".goose",
    ".rt",
];
const SOURCE_FILTER_VALUES: &[&str] = &[
    "rust",
    "rs",
    "php",
    "blade",
    "typescript",
    "ts",
    "tsx",
    "mts",
    "cts",
    "python",
    "py",
    "pyi",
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
    "goose",
    "rattle",
    "rt",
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
    "goose",
    "rattle",
];

thread_local! {
    static LAST_PARSER: Cell<Option<(ParserPoolKey, Parser)>> = const { Cell::new(None) };
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
    Goose,
    Rattle,
}

impl ParserPoolKey {
    /// Reader tables use contiguous discriminants ending at `Rattle`.
    const COUNT: usize = Self::Rattle as usize + 1;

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
            SymbolLanguage::Goose => Self::Goose,
            SymbolLanguage::Rattle => Self::Rattle,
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

    fn tree_sitter_language(self) -> frigg_syntax::Language {
        match self {
            Self::Rust => frigg_grammar_rust::LANGUAGE.into(),
            Self::Php => frigg_grammar_php::LANGUAGE.into(),
            Self::TypeScript => frigg_grammar_typescript::LANGUAGE_TYPESCRIPT.into(),
            Self::Tsx => frigg_grammar_typescript::LANGUAGE_TSX.into(),
            Self::Python => frigg_grammar_python::LANGUAGE.into(),
            Self::Go => frigg_grammar_go::LANGUAGE.into(),
            Self::Kotlin => frigg_grammar_kotlin::LANGUAGE.into(),
            Self::Java => frigg_grammar_java::LANGUAGE.into(),
            Self::Lua => frigg_grammar_lua::LANGUAGE.into(),
            Self::Roc => frigg_grammar_roc::LANGUAGE.into(),
            Self::Nim => frigg_grammar_nim::LANGUAGE.into(),
            Self::Blood => frigg_grammar_blood::LANGUAGE.into(),
            Self::Goose => frigg_grammar_goose::LANGUAGE.into(),
            Self::Rattle => frigg_grammar_rattle::LANGUAGE.into(),
        }
    }
}

/// Parser lease that replaces the thread's cached parser on drop.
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
        if let Some(parser) = self.parser.take() {
            LAST_PARSER.set(Some((self.key, parser)));
        }
    }
}

/// Tool capability used to filter languages and file extensions.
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

/// Reported support level for a language and capability.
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

/// Support matrix covering tool capabilities, navigation and optional accelerators.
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
    Goose,
    Rattle,
}

impl SymbolLanguage {
    pub(crate) const ALL: [Self; 14] = [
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
        Self::Goose,
        Self::Rattle,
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
        if goose::is_goose_path(path) {
            return Some(Self::Goose);
        }
        match path.extension().and_then(|extension| extension.to_str()) {
            Some("rs") => Some(Self::Rust),
            Some("rt") => Some(Self::Rattle),
            Some("php") => Some(Self::Php),
            None if frigg_scip_php::is_artisan_path(path) => Some(Self::Php),
            _ => None,
        }
    }

    /// Classifies names independently of outline support: PHP for Blade
    /// and TypeScript for JavaScript.
    pub(crate) fn of_names_in(path: &Path) -> Option<Self> {
        match Self::from_path(path) {
            Some(Self::Blade) => Some(Self::Php),
            None => match path.extension()?.to_str()? {
                "js" | "jsx" | "mjs" | "cjs" => Some(Self::TypeScript),
                _ => None,
            },
            language => language,
        }
    }

    /// Parses user-facing language aliases such as `ts`, `py`, or `blade`.
    pub fn parse_alias(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "rust" | "rs" => Some(Self::Rust),
            "php" => Some(Self::Php),
            "blade" => Some(Self::Blade),
            "typescript" | "ts" | "tsx" | "mts" | "cts" => Some(Self::TypeScript),
            "python" | "py" | "pyi" => Some(Self::Python),
            "go" | "golang" => Some(Self::Go),
            "kotlin" | "kt" | "kts" => Some(Self::Kotlin),
            "java" => Some(Self::Java),
            "lua" => Some(Self::Lua),
            "roc" => Some(Self::Roc),
            "nim" | "nims" => Some(Self::Nim),
            "blood" => Some(Self::Blood),
            "goose" => Some(Self::Goose),
            "rattle" | "rt" => Some(Self::Rattle),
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
            Self::Goose => "goose",
            Self::Rattle => "rattle",
        }
    }

    pub(crate) fn display_name(self) -> &'static str {
        match self {
            Self::Rust => "Rust",
            Self::Php => "PHP",
            Self::Blade => "Blade",
            Self::TypeScript => "TypeScript / TSX / MTS / CTS",
            Self::Python => "Python",
            Self::Go => "Go",
            Self::Kotlin => "Kotlin / KTS",
            Self::Java => "Java",
            Self::Lua => "Lua",
            Self::Roc => "Roc",
            Self::Nim => "Nim",
            Self::Blood => "Blood",
            Self::Goose => "Goose",
            Self::Rattle => "Rattle",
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
        matches!(
            self,
            Self::Rust | Self::Php | Self::Blade | Self::Blood | Self::Goose | Self::Rattle
        )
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

/// Accepts a language alias only if the requested tool capability is supported.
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

/// Maps source and documentation paths to language labels for semantic chunking.
pub(crate) fn semantic_chunk_language_for_path(path: &Path) -> Option<&'static str> {
    if blade::is_blade_path(path) {
        return Some(SymbolLanguage::Blade.as_str());
    }

    let Some(extension) = path.extension().and_then(|extension| extension.to_str()) else {
        return frigg_scip_php::is_artisan_path(path).then_some(SymbolLanguage::Php.as_str());
    };
    if extension.eq_ignore_ascii_case("rs") {
        return Some(SymbolLanguage::Rust.as_str());
    }
    if extension == "rt" {
        return Some(SymbolLanguage::Rattle.as_str());
    }
    if extension.eq_ignore_ascii_case("php") {
        return Some(SymbolLanguage::Php.as_str());
    }
    if blood::is_blood_path(path) {
        return Some(SymbolLanguage::Blood.as_str());
    }
    if goose::is_goose_path(path) {
        return Some(SymbolLanguage::Goose.as_str());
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

/// Syntax-based fallback for implementation lookup without precise index coverage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HeuristicImplementationStrategy {
    RustImplBlocks,
    PhpDeclarationRelations,
    BloodImplsAndLayers,
}

pub(crate) fn heuristic_implementation_strategy(
    language: SymbolLanguage,
) -> Option<HeuristicImplementationStrategy> {
    match language {
        SymbolLanguage::Rust | SymbolLanguage::Rattle => {
            Some(HeuristicImplementationStrategy::RustImplBlocks)
        }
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
        | SymbolLanguage::Nim
        | SymbolLanguage::Goose => None,
    }
}

pub(crate) fn tree_sitter_language_for_path(
    language: SymbolLanguage,
    path: &Path,
) -> FriggResult<frigg_syntax::Language> {
    ParserPoolKey::for_path(language, path).map(ParserPoolKey::tree_sitter_language)
}

pub(crate) fn parser_for_language(language: SymbolLanguage) -> FriggResult<PooledParser> {
    Ok(pooled_parser(ParserPoolKey::for_language(language)?))
}

/// Borrows a pooled Tree-sitter parser configured for the language and path-specific grammar variant.
pub(crate) fn parser_for_path(language: SymbolLanguage, path: &Path) -> FriggResult<PooledParser> {
    Ok(pooled_parser(ParserPoolKey::for_path(language, path)?))
}

fn pooled_parser(key: ParserPoolKey) -> PooledParser {
    let parser = match LAST_PARSER.take() {
        Some((of, parser)) if of == key => parser,
        _ if key == ParserPoolKey::Blood => frigg_scip_blood::parser(),
        _ => Parser::new(key.tree_sitter_language()),
    };
    PooledParser {
        key,
        parser: Some(parser),
    }
}

/// Extracts one declaration from a node, or `None` when it contributes no outline symbol.
pub(crate) type SymbolReader = fn(&str, Node<'_>) -> Option<(SymbolKind, String)>;

/// Caches the node-kind dispatch table per grammar, including separate TypeScript and TSX tables.
pub(crate) fn symbol_readers(
    language: SymbolLanguage,
    path: &Path,
) -> FriggResult<&'static KindTable<SymbolReader>> {
    static READERS: [OnceLock<KindTable<SymbolReader>>; ParserPoolKey::COUNT] =
        [const { OnceLock::new() }; ParserPoolKey::COUNT];

    let key = ParserPoolKey::for_path(language, path)?;
    Ok(READERS[key as usize].get_or_init(|| {
        let reader_for_kind = match key {
            ParserPoolKey::Rust => rust::symbol_reader,
            ParserPoolKey::Rattle => rattle::symbol_reader,
            ParserPoolKey::Php => php::symbol_reader,
            ParserPoolKey::TypeScript | ParserPoolKey::Tsx => typescript::symbol_reader,
            ParserPoolKey::Python => python::symbol_reader,
            ParserPoolKey::Go => go::symbol_reader,
            ParserPoolKey::Kotlin => kotlin::symbol_reader,
            ParserPoolKey::Java => java::symbol_reader,
            ParserPoolKey::Lua => lua::symbol_reader,
            ParserPoolKey::Roc => roc::symbol_reader,
            ParserPoolKey::Nim => nim::symbol_reader,
            // Blood and Goose need file-wide context to name declarations.
            ParserPoolKey::Blood | ParserPoolKey::Goose => |_: &str| None,
        };
        KindTable::new(key.tree_sitter_language(), reader_for_kind)
    }))
}

pub(super) fn node_name_text(node: Node<'_>, source: &str) -> Option<String> {
    node_field_text(node, source, "name").or_else(|| {
        node.named_children()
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
    fn typescript_modules_are_sources_but_javascript_only_shares_name_resolution() {
        let ts = Some(SymbolLanguage::TypeScript);
        for alias in ["mts", "cts"] {
            assert_eq!(SymbolLanguage::parse_alias(alias), ts);
            assert!(SymbolLanguage::supported_search_filter_values().contains(&alias));
        }
        for name in ["loader.MTS", "index.CtS"] {
            assert_eq!(SymbolLanguage::from_path(Path::new(name)), ts);
        }
        for name in ["app.js", "app.jsx", "app.mjs", "app.cjs"] {
            assert_eq!(SymbolLanguage::from_path(Path::new(name)), None);
            assert_eq!(SymbolLanguage::of_names_in(Path::new(name)), ts);
        }
    }

    #[test]
    fn pooled_parser_handles_tsx_path_sensitive_grammar() {
        let source = "export const Button = () => <button>ok</button>;";
        // Switching grammars on the same thread must replace the cached parser.
        for path in ["view.tsx", "a.ts", "b.mts", "c.cts", "view.tsx"] {
            let mut parser = parser_for_path(SymbolLanguage::TypeScript, Path::new(path))
                .expect("pooled parser should resolve");
            let tree = parser.parse(source).expect("pooled parser should parse");
            let reads_jsx = path.ends_with(".tsx");
            assert_eq!(tree.root_node().has_error(), !reads_jsx, "{path}");
        }
    }

    #[test]
    fn pooled_parser_reuses_language_configuration_across_calls() {
        let path = Path::new("module.rs");
        let source = "pub fn handle_checkout_request() {}";

        for _ in 0..3 {
            let mut parser =
                parser_for_path(SymbolLanguage::Rust, path).expect("rust parser should resolve");
            let tree = parser.parse(source).ok_or_else(|| {
                FriggError::Internal("pooled parser should parse repeatedly".to_owned())
            });
            assert!(tree.is_ok());
        }
    }
}
