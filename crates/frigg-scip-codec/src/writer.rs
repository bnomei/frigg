//! Streaming SCIP writer for built-in indexers.
//!
//! ```
//! use frigg_scip_codec::{
//!     SCIP_SYMBOL_ROLE_DEFINITION,
//!     ScipDocument, ScipMetadata, ScipOccurrence, ScipRange, ScipSymbol, ScipSymbolKind,
//!     ScipWriter,
//! };
//!
//! let metadata = ScipMetadata {
//!     tool_name: "frigg-example",
//!     tool_version: "1.0.0",
//!     project_root: "file:///work/demo",
//! };
//! let mut writer = ScipWriter::new(Vec::new(), &metadata)?;
//! writer.write_document(&ScipDocument {
//!     language: "example",
//!     relative_path: "src/main.ex",
//!     occurrences: &[ScipOccurrence {
//!         symbol: "example . demo . main().",
//!         range: ScipRange::on_line(0, 3, 7),
//!         symbol_roles: SCIP_SYMBOL_ROLE_DEFINITION,
//!     }],
//!     symbols: &[ScipSymbol {
//!         symbol: "example . demo . main().",
//!         display_name: "main",
//!         kind: ScipSymbolKind::Function,
//!         relationships: &[],
//!     }],
//! })?;
//! let bytes = writer.finish()?;
//! # assert!(!bytes.is_empty());
//! # Ok::<(), std::io::Error>(())
//! ```

use std::io;

use super::ScipSymbolKind;
use super::field;
use super::wire::{put_message, put_number, put_text, put_varint};

/// `TextEncoding.UTF8` in the SCIP schema.
const TEXT_ENCODING_UTF8: u64 = 1;
/// `PositionEncoding.UTF8CodeUnitOffsetFromLineStart` in the SCIP schema.
const POSITION_ENCODING_UTF8: u64 = 1;

/// Describes the indexer and the project. A SCIP index starts with exactly one of these.
#[derive(Debug, Clone, Copy)]
pub struct ScipMetadata<'a> {
    pub tool_name: &'a str,
    pub tool_version: &'a str,
    /// `file://` URI of the directory that document paths are relative to.
    pub project_root: &'a str,
}

/// Occurrences and symbol definitions for one project-relative source file.
#[derive(Debug, Clone, Copy)]
pub struct ScipDocument<'a> {
    /// Language name, such as `rust`.
    pub language: &'a str,
    /// Path relative to the project root, with `/` separators.
    pub relative_path: &'a str,
    pub occurrences: &'a [ScipOccurrence<'a>],
    /// Symbols that this file defines.
    pub symbols: &'a [ScipSymbol<'a>],
}

/// One appearance of a symbol in a document.
#[derive(Debug, Clone, Copy)]
pub struct ScipOccurrence<'a> {
    pub symbol: &'a str,
    pub range: ScipRange,
    /// Bit set: 1 definition, 2 import, 4 write, 8 read, 16 generated, 32 test, 64 forward
    /// definition. Zero is a plain reference.
    pub symbol_roles: u32,
}

/// Half-open source range. Lines and columns count from zero, and columns count UTF-8
/// bytes. Coordinates must fit SCIP's signed `int32` fields; the writer does not check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScipRange {
    pub start_line: u32,
    pub start_column: u32,
    pub end_line: u32,
    pub end_column: u32,
}

impl ScipRange {
    /// `end_column` is the exclusive byte offset on `line`.
    pub const fn on_line(line: u32, start_column: u32, end_column: u32) -> Self {
        Self {
            start_line: line,
            start_column,
            end_line: line,
            end_column,
        }
    }
}

/// Describes a symbol that a document defines.
#[derive(Debug, Clone, Copy)]
pub struct ScipSymbol<'a> {
    /// Symbol string in SCIP syntax, the same one that its occurrences use.
    pub symbol: &'a str,
    /// Human-readable name without the SCIP descriptor, such as `main`.
    pub display_name: &'a str,
    pub kind: ScipSymbolKind,
    pub relationships: &'a [ScipRelationship<'a>],
}

/// Relationship from a symbol to another one. Set at least one flag.
#[derive(Debug, Clone, Copy, Default)]
pub struct ScipRelationship<'a> {
    pub symbol: &'a str,
    /// References to the other symbol count as references to this one.
    pub is_reference: bool,
    /// This symbol implements the other one.
    pub is_implementation: bool,
    /// The other symbol is the type of this one.
    pub is_type_definition: bool,
    /// The other symbol holds the definition of this one.
    pub is_definition: bool,
}

/// Streams a SCIP index without validating records. Supply nonempty symbols,
/// project-relative paths without parent escapes, ordered range endpoints and at
/// least one flag per relationship. Call [`Self::finish`] to flush the output.
#[derive(Debug)]
pub struct ScipWriter<W> {
    out: W,
    buffer: Vec<u8>,
}

impl<W: io::Write> ScipWriter<W> {
    /// Starts an index by writing its metadata.
    pub fn new(mut out: W, metadata: &ScipMetadata<'_>) -> io::Result<Self> {
        let mut buffer = Vec::new();
        put_message(&mut buffer, field::index::METADATA, |out| {
            put_message(out, field::metadata::TOOL_INFO, |out| {
                put_text(out, field::tool_info::NAME, metadata.tool_name);
                put_text(out, field::tool_info::VERSION, metadata.tool_version);
            });
            put_text(out, field::metadata::PROJECT_ROOT, metadata.project_root);
            put_number(
                out,
                field::metadata::TEXT_DOCUMENT_ENCODING,
                TEXT_ENCODING_UTF8,
            );
        });
        out.write_all(&buffer)?;
        Ok(Self { out, buffer })
    }

    /// Appends one document. Write each source file once. An I/O error may leave a
    /// partial field in the output, so retrying on the same stream is not safe.
    pub fn write_document(&mut self, document: &ScipDocument<'_>) -> io::Result<()> {
        self.buffer.clear();
        put_document(&mut self.buffer, document);
        self.out.write_all(&self.buffer)
    }

    /// Flushes the index and returns the underlying writer.
    pub fn finish(mut self) -> io::Result<W> {
        self.out.flush()?;
        Ok(self.out)
    }
}

/// Appends one `Index.documents` field, including the tag and length but no index metadata.
/// The bytes can be copied directly into an index after its metadata. The same input
/// requirements as for [`ScipWriter`] apply.
pub fn put_document(out: &mut Vec<u8>, document: &ScipDocument<'_>) {
    put_document_with(
        out,
        document.language,
        document.relative_path,
        document.occurrences.iter().copied(),
        |out| {
            for symbol in document.symbols {
                put_symbol(
                    out,
                    symbol.symbol,
                    symbol.display_name,
                    symbol.kind,
                    symbol.relationships.iter().copied(),
                );
            }
        },
    );
}

/// The resolver can translate document-local IDs as it writes each field.
pub(super) fn put_document_with<'a>(
    out: &mut Vec<u8>,
    language: &str,
    path: &str,
    occurrences: impl Iterator<Item = ScipOccurrence<'a>>,
    write_symbols: impl FnOnce(&mut Vec<u8>),
) {
    put_message(out, field::index::DOCUMENTS, |out| {
        put_text(out, field::document::RELATIVE_PATH, path);
        for occurrence in occurrences {
            put_message(out, field::document::OCCURRENCES, |out| {
                put_occurrence(out, &occurrence);
            });
        }
        write_symbols(out);
        put_text(out, field::document::LANGUAGE, language);
        put_number(
            out,
            field::document::POSITION_ENCODING,
            POSITION_ENCODING_UTF8,
        );
    });
}

/// The packed `range` list also works with consumers that ignore typed ranges.
fn put_occurrence(out: &mut Vec<u8>, occurrence: &ScipOccurrence<'_>) {
    let range = occurrence.range;
    put_message(out, field::occurrence::RANGE, |out| {
        put_varint(out, range.start_line.into());
        put_varint(out, range.start_column.into());
        if range.end_line != range.start_line {
            put_varint(out, range.end_line.into());
        }
        put_varint(out, range.end_column.into());
    });
    put_text(out, field::occurrence::SYMBOL, occurrence.symbol);
    put_number(
        out,
        field::occurrence::SYMBOL_ROLES,
        occurrence.symbol_roles.into(),
    );
}

pub(super) fn put_symbol<'a>(
    out: &mut Vec<u8>,
    symbol: &str,
    display_name: &str,
    kind: ScipSymbolKind,
    relationships: impl Iterator<Item = ScipRelationship<'a>>,
) {
    put_message(out, field::document::SYMBOLS, |out| {
        put_text(out, field::symbol_information::SYMBOL, symbol);
        for relationship in relationships {
            put_message(out, field::symbol_information::RELATIONSHIPS, |out| {
                put_text(out, field::relationship::SYMBOL, relationship.symbol);
                for (field, flag) in [
                    (field::relationship::IS_REFERENCE, relationship.is_reference),
                    (
                        field::relationship::IS_IMPLEMENTATION,
                        relationship.is_implementation,
                    ),
                    (
                        field::relationship::IS_TYPE_DEFINITION,
                        relationship.is_type_definition,
                    ),
                    (
                        field::relationship::IS_DEFINITION,
                        relationship.is_definition,
                    ),
                ] {
                    put_number(out, field, flag.into());
                }
            });
        }
        put_number(out, field::symbol_information::KIND, kind as u64);
        put_text(out, field::symbol_information::DISPLAY_NAME, display_name);
    });
}
