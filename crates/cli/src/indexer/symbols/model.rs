//! Symbol identity, source coordinates and serialized results for structural search and navigation.

use std::fmt;

use serde::{Deserializer, Serializer};

use super::*;
use crate::domain::model::GeneratedStructuralFollowUp;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
/// Normalized symbol categories shared across language adapters.
pub enum SymbolKind {
    Module,
    Component,
    Section,
    Slot,
    Struct,
    Enum,
    EnumCase,
    Trait,
    Impl,
    Function,
    Method,
    TypeAlias,
    Const,
    Static,
    Class,
    Object,
    Interface,
    PhpTrait,
    PhpEnum,
    Property,
    Constant,
    Type,
    Variable,
    Field,
}

impl SymbolKind {
    /// Every kind, in the order of the declaration.
    pub(crate) const ALL: [Self; 24] = [
        Self::Module,
        Self::Component,
        Self::Section,
        Self::Slot,
        Self::Struct,
        Self::Enum,
        Self::EnumCase,
        Self::Trait,
        Self::Impl,
        Self::Function,
        Self::Method,
        Self::TypeAlias,
        Self::Const,
        Self::Static,
        Self::Class,
        Self::Object,
        Self::Interface,
        Self::PhpTrait,
        Self::PhpEnum,
        Self::Property,
        Self::Constant,
        Self::Type,
        Self::Variable,
        Self::Field,
    ];

    /// Stable snake_case label for the symbol kind used in ids, logs, and wire formats.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Module => "module",
            Self::Component => "component",
            Self::Section => "section",
            Self::Slot => "slot",
            Self::Struct => "struct",
            Self::Enum => "enum",
            Self::EnumCase => "enum_case",
            Self::Trait => "trait",
            Self::Impl => "impl",
            Self::Function => "function",
            Self::Method => "method",
            Self::TypeAlias => "type_alias",
            Self::Const => "const",
            Self::Static => "static",
            Self::Class => "class",
            Self::Object => "object",
            Self::Interface => "interface",
            Self::PhpTrait => "php_trait",
            Self::PhpEnum => "php_enum",
            Self::Property => "property",
            Self::Constant => "constant",
            Self::Type => "type",
            Self::Variable => "variable",
            Self::Field => "field",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
/// Half-open source range. Byte offsets are zero-based; lines and byte columns are
/// one-based. The end line and column describe the exclusive `end_byte` position.
pub struct SourceSpan {
    pub start_byte: usize,
    pub end_byte: usize,
    pub start_line: usize,
    pub start_column: usize,
    pub end_line: usize,
    pub end_column: usize,
}

/// Versioned hash of language, kind, normalized path, name and byte range. The wire form
/// `sym-` followed by 64 lowercase hex digits preserves the binary sort order.
#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct StableSymbolId([u8; blake3::OUT_LEN]);

impl StableSymbolId {
    const PREFIX: &str = "sym-";

    pub(crate) fn parse(text: &str) -> Option<Self> {
        let digits = text.strip_prefix(Self::PREFIX)?;
        // BLAKE3 accepts uppercase hex, but symbol ids have one canonical spelling.
        let is_written = !digits.bytes().any(|byte| byte.is_ascii_uppercase());
        let hash = blake3::Hash::from_hex(digits).ok()?;
        is_written.then_some(Self::from(hash))
    }
}

impl From<blake3::Hash> for StableSymbolId {
    fn from(hash: blake3::Hash) -> Self {
        Self(hash.into())
    }
}

impl fmt::Display for StableSymbolId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(Self::PREFIX)?;
        formatter.write_str(&blake3::Hash::from_bytes(self.0).to_hex())
    }
}

impl fmt::Debug for StableSymbolId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, formatter)
    }
}

impl Serialize for StableSymbolId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for StableSymbolId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Self::parse(&text).ok_or_else(|| serde::de::Error::custom("not the id of a symbol"))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
/// An outline entry. Its span can cover the whole declaration, not just the name,
/// so moving or resizing the declaration can change its stable id.
pub struct SymbolDefinition {
    pub stable_id: StableSymbolId,
    pub language: SymbolLanguage,
    pub kind: SymbolKind,
    pub name: String,
    /// Shared across all definitions extracted from the same file.
    pub path: Arc<Path>,
    pub line: usize,
    pub span: SourceSpan,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
/// Per-file symbol extraction failure carried alongside successful symbols in batch output.
pub struct SymbolExtractionDiagnostic {
    pub path: PathBuf,
    pub language: Option<SymbolLanguage>,
    pub message: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SymbolExtractionOutput {
    pub symbols: Vec<SymbolDefinition>,
    pub diagnostics: Vec<SymbolExtractionDiagnostic>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
/// Selects whether structural search returns flat captures or grouped match rows.
pub enum StructuralQueryResultMode {
    Matches,
    Captures,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
/// Policy for choosing the anchor capture that defines a structural query match excerpt.
pub enum StructuralQueryAnchorSelection {
    PrimaryCapture,
    MatchCapture,
    FirstUsefulNamedCapture,
    FirstCapture,
    CaptureRow,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
/// A named capture from either query engine. The excerpt is trimmed; the span
/// retains the full range of the captured node.
pub struct StructuralQueryCapture {
    pub name: String,
    pub span: SourceSpan,
    pub excerpt: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
/// A structural search row. Its span and excerpt describe the anchor capture,
/// not the union of all captures in a grouped match.
pub struct StructuralQueryMatch {
    pub span: SourceSpan,
    pub excerpt: String,
    pub anchor_capture_name: Option<String>,
    pub anchor_selection: StructuralQueryAnchorSelection,
    pub captures: Vec<StructuralQueryCapture>,
    pub follow_up_structural: Vec<GeneratedStructuralFollowUp>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
/// One syntax-tree node with kind metadata and a bounded source excerpt.
pub struct SyntaxTreeInspectionNode {
    pub kind: String,
    pub named: bool,
    pub span: SourceSpan,
    pub excerpt: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
/// Syntax neighborhood around a useful named node when available. `raw_focus`
/// preserves the node at the cursor before promotion and is absent for root inspection.
pub struct SyntaxTreeInspection {
    pub language: SymbolLanguage,
    pub focus: SyntaxTreeInspectionNode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_focus: Option<SyntaxTreeInspectionNode>,
    pub ancestors: Vec<SyntaxTreeInspectionNode>,
    pub children: Vec<SyntaxTreeInspectionNode>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HeuristicReferenceConfidence {
    Low,
    Medium,
    High,
}

impl From<HeuristicConfidence> for HeuristicReferenceConfidence {
    fn from(value: HeuristicConfidence) -> Self {
        match value {
            HeuristicConfidence::Low => Self::Low,
            HeuristicConfidence::Medium => Self::Medium,
            HeuristicConfidence::High => Self::High,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
/// Evidence backing one heuristic reference, either graph-derived or lexical.
pub enum HeuristicReferenceEvidence {
    GraphRelation {
        source_symbol_id: String,
        relation: String,
    },
    LexicalToken,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
/// A possible reference inferred without a precise SCIP occurrence. Lexical hits use
/// one-based byte columns; a graph hint alone points at column one of the source symbol's line.
pub struct HeuristicReference {
    pub repository_id: String,
    pub symbol_id: String,
    pub symbol_name: String,
    pub path: PathBuf,
    pub line: usize,
    pub column: usize,
    pub confidence: HeuristicReferenceConfidence,
    pub heuristic: bool,
    pub evidence: HeuristicReferenceEvidence,
}
