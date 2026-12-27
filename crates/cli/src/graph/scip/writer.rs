//! Streaming SCIP writer for indexers that live inside Frigg.
//!
//! Create a [`ScipWriter`], write one [`ScipDocument`] per source file, then call
//! [`ScipWriter::finish`]. Only the document being written is held in memory.
//!
//! ```
//! use frigg::graph::SCIP_SYMBOL_ROLE_DEFINITION;
//! use frigg::graph::scip::{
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
//!
//! The writer does not check records. Frigg refuses to load an index that has an empty symbol, an
//! absolute or parent-relative path, a range that ends before it starts, or a relationship without
//! a flag.

use std::io;

use super::ScipSymbolKind;
use super::field;
use super::wire::{put_length_prefix, put_message, put_number, put_text, put_varint};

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

/// Everything an index says about one source file.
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

/// Half-open source range. Lines and columns count from zero, and columns count UTF-8 bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScipRange {
    pub start_line: u32,
    pub start_column: u32,
    pub end_line: u32,
    pub end_column: u32,
}

impl ScipRange {
    /// A range within a single line.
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
    /// Name to show to people, such as `main`.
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

/// Writes a SCIP index to `out`, one document at a time.
#[derive(Debug)]
pub struct ScipWriter<W> {
    out: W,
    buffer: Vec<u8>,
}

impl<W: io::Write> ScipWriter<W> {
    /// Starts an index by writing its metadata.
    pub fn new(out: W, metadata: &ScipMetadata<'_>) -> io::Result<Self> {
        let mut writer = Self {
            out,
            buffer: Vec::new(),
        };
        writer.write_message(field::index::METADATA, |out| {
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
        })?;
        Ok(writer)
    }

    /// Appends one document. Write each source file once.
    pub fn write_document(&mut self, document: &ScipDocument<'_>) -> io::Result<()> {
        self.write_message(field::index::DOCUMENTS, |out| {
            put_text(out, field::document::RELATIVE_PATH, document.relative_path);
            for occurrence in document.occurrences {
                put_message(out, field::document::OCCURRENCES, |out| {
                    put_occurrence(out, occurrence);
                });
            }
            for symbol in document.symbols {
                put_message(out, field::document::SYMBOLS, |out| put_symbol(out, symbol));
            }
            put_text(out, field::document::LANGUAGE, document.language);
            put_number(
                out,
                field::document::POSITION_ENCODING,
                POSITION_ENCODING_UTF8,
            );
        })
    }

    /// Flushes the index and returns the underlying writer.
    pub fn finish(mut self) -> io::Result<W> {
        self.out.flush()?;
        Ok(self.out)
    }

    fn write_message(&mut self, field: u32, encode: impl FnOnce(&mut Vec<u8>)) -> io::Result<()> {
        self.buffer.clear();
        encode(&mut self.buffer);
        let mut prefix = Vec::new();
        put_length_prefix(&mut prefix, field, self.buffer.len());
        self.out.write_all(&prefix)?;
        self.out.write_all(&self.buffer)
    }
}

/// Uses the `range` list because every SCIP consumer reads it; the newer typed ranges are larger
/// and older consumers ignore them.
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

fn put_symbol(out: &mut Vec<u8>, symbol: &ScipSymbol<'_>) {
    put_text(out, field::symbol_information::SYMBOL, symbol.symbol);
    for relationship in symbol.relationships {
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
    put_number(out, field::symbol_information::KIND, symbol.kind as u64);
    put_text(
        out,
        field::symbol_information::DISPLAY_NAME,
        symbol.display_name,
    );
}
