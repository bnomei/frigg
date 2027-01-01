//! SCIP document lookup and record decoding. Protobuf records borrow from a
//! caller-supplied document buffer. JSON input deserializes into the same record types.

use std::borrow::Cow;
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::ops::Range;

use serde::{Deserialize, Deserializer};
use thiserror::Error;

use super::field;
use super::wire::{Message, Value, WireError};

#[derive(Debug, Error)]
pub enum ScipReadError {
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error(transparent)]
    Wire(#[from] WireError),
}

/// Finds and reads the documents of a protobuf SCIP index.
pub struct ScipIndexReader<R> {
    payload: R,
    size: usize,
}

impl<R: Read + Seek> ScipIndexReader<R> {
    /// `size` is the index length in bytes, measured from the start of `payload`.
    pub fn new(payload: R, size: usize) -> Self {
        Self { payload, size }
    }

    /// Scans all top-level fields, returning the total document count and the first
    /// `limit` body ranges, excluding tags and lengths. The caller enforces any count limit.
    pub fn find_documents(
        &mut self,
        limit: usize,
    ) -> Result<(usize, Vec<Range<usize>>), ScipReadError> {
        self.payload.rewind()?;
        let mut payload = BufReader::new(&mut self.payload);
        let mut documents = Vec::new();
        let mut count = 0;
        let mut at = 0;
        while at < self.size {
            let mut head = [0; Message::MAX_HEAD];
            let head = &mut head[..Message::MAX_HEAD.min(self.size - at)];
            payload.read_exact(head)?;
            let (number, body, is_message) = Message::new(head, at).locate_field(self.size)?;
            payload.seek_relative(body.end as i64 - (at + head.len()) as i64)?;
            at = body.end;
            if is_message && number == field::index::DOCUMENTS {
                count += 1;
                if documents.len() < limit {
                    documents.push(body);
                }
            }
        }
        Ok((count, documents))
    }

    /// Loads a body range from [`Self::find_documents`], replacing the buffer contents.
    /// Apply any byte limit first: this reserves space for the entire range. A short
    /// read returns [`io::ErrorKind::UnexpectedEof`].
    pub fn read(&mut self, part: Range<usize>, bytes: &mut Vec<u8>) -> io::Result<()> {
        bytes.clear();
        bytes.reserve(part.len());
        self.payload.seek(SeekFrom::Start(part.start as u64))?;
        self.payload
            .by_ref()
            .take(part.len() as u64)
            .read_to_end(bytes)?;
        if bytes.len() < part.len() {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        Ok(())
    }
}

/// Unit of the document's line-relative column offsets. The reader preserves
/// these offsets; conversion to UTF-8 bytes requires the source text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColumnUnit {
    Byte,
    /// UTF-16 code units, counting a surrogate pair as two.
    Utf16,
    /// Unicode scalar values, not grapheme clusters.
    Char,
}

/// Independent passes over one borrowed document for metadata, occurrences and symbols.
/// Stop a pass at the first wire error: a malformed header can leave the iterator
/// at the same byte. A successful metadata pass does not validate nested records.
#[derive(Clone, Copy)]
pub struct ScipDocumentReader<'a> {
    body: Message<'a>,
}

impl<'a> ScipDocumentReader<'a> {
    /// Pass a document body and its start offset in the index for absolute wire errors.
    pub fn new(bytes: &'a [u8], offset: usize) -> Self {
        Self {
            body: Message::new(bytes, offset),
        }
    }

    /// Scans the entire document. Missing paths default to `""`; missing or unknown
    /// position encodings default to byte offsets.
    pub fn path_and_column_unit(self) -> Result<(&'a str, ColumnUnit), WireError> {
        let mut body = self.body;
        let mut found = ("", ColumnUnit::Byte);
        while let Some(field) = body.next_field()? {
            match field {
                (field::document::RELATIVE_PATH, Value::Message(text)) => found.0 = text.text()?,
                (field::document::POSITION_ENCODING, Value::Varint(number)) => {
                    found.1 = match number {
                        2 => ColumnUnit::Utf16,
                        3 => ColumnUnit::Char,
                        _ => ColumnUnit::Byte,
                    };
                }
                _ => {}
            }
        }
        Ok(found)
    }

    /// Decodes occurrences in wire order. A typed range takes precedence over the
    /// legacy coordinate list regardless of field order.
    pub fn occurrences(self) -> impl Iterator<Item = Result<ScipOccurrenceRecord<'a>, WireError>> {
        let mut body = self.body;
        std::iter::from_fn(move || next_message(&mut body, field::document::OCCURRENCES))
            .map(|message| ScipOccurrenceRecord::decode(message?))
    }

    /// Decodes symbol descriptions and their outgoing relationships. Symbols
    /// mentioned only in occurrences have no record in this pass.
    pub fn symbols(self) -> impl Iterator<Item = Result<ScipSymbolRecord<'a>, WireError>> {
        let mut body = self.body;
        std::iter::from_fn(move || next_message(&mut body, field::document::SYMBOLS))
            .map(|message| ScipSymbolRecord::decode(message?))
    }
}

/// Skips to the next nested message in field `wanted`.
fn next_message<'a>(
    message: &mut Message<'a>,
    wanted: u32,
) -> Option<Result<Message<'a>, WireError>> {
    loop {
        match message.next_field() {
            Ok(Some((number, Value::Message(nested)))) if number == wanted => {
                return Some(Ok(nested));
            }
            Ok(Some(_)) => {}
            Ok(None) => return None,
            Err(error) => return Some(Err(error)),
        }
    }
}

/// Unvalidated symbol occurrence from protobuf or JSON input.
#[derive(Debug, Deserialize)]
pub struct ScipOccurrenceRecord<'a> {
    #[serde(borrow)]
    pub symbol: Cow<'a, str>,
    pub range: ScipRangeRecord,
    #[serde(default, deserialize_with = "u32_as_i64")]
    pub symbol_roles: i64,
}

impl<'a> ScipOccurrenceRecord<'a> {
    fn decode(mut message: Message<'a>) -> Result<Self, WireError> {
        let mut symbol = "";
        let mut range = ScipRangeRecord::default();
        let mut typed_range = None;
        let mut symbol_roles = 0;
        while let Some((number, value)) = message.next_field()? {
            match (number, value) {
                (field::occurrence::RANGE, Value::Message(mut packed)) => {
                    while !packed.is_empty() {
                        range.push(int32(packed.varint()?));
                    }
                }
                // Parsers must also accept the unpacked form of a repeated number.
                (field::occurrence::RANGE, Value::Varint(value)) => range.push(int32(value)),
                (field::occurrence::SINGLE_LINE_RANGE, Value::Message(range)) => {
                    typed_range = Some(ScipRangeRecord::decode_typed(range, 3)?);
                }
                (field::occurrence::MULTI_LINE_RANGE, Value::Message(range)) => {
                    typed_range = Some(ScipRangeRecord::decode_typed(range, 4)?);
                }
                (field::occurrence::SYMBOL, Value::Message(text)) => symbol = text.text()?,
                (field::occurrence::SYMBOL_ROLES, Value::Varint(value)) => {
                    symbol_roles = int32(value);
                }
                _ => {}
            }
        }
        Ok(Self {
            symbol: Cow::Borrowed(symbol),
            // Indexers that write both forms expect readers to prefer the typed one.
            range: typed_range.unwrap_or(range),
            symbol_roles,
        })
    }
}

/// Retains up to four coordinates and the full count so validation can reject excess values.
#[derive(Debug, Default, Deserialize)]
#[serde(from = "Vec<u32>")]
pub struct ScipRangeRecord {
    values: [i64; 4],
    length: usize,
}

impl ScipRangeRecord {
    /// Decodes a `SingleLineRange` (three numbers) or `MultiLineRange` (four numbers), whose
    /// fields count up from 1 in the same order as the list form. A missing field is zero.
    fn decode_typed(mut message: Message<'_>, length: usize) -> Result<Self, WireError> {
        let mut values = [0; 4];
        while let Some((number, value)) = message.next_field()? {
            if let (Some(slot), Value::Varint(value)) =
                (values[..length].get_mut(number as usize - 1), value)
            {
                *slot = int32(value);
            }
        }
        Ok(Self { values, length })
    }

    fn push(&mut self, value: i64) {
        if let Some(slot) = self.values.get_mut(self.length) {
            *slot = value;
        }
        self.length = self.length.saturating_add(1);
    }

    /// Returns raw coordinates, or `None` for more than four values. Callers must
    /// check for `[line, start, end]` or `[start_line, start, end_line, end]`
    /// and reject negative or reversed positions.
    pub fn values(&self) -> Option<&[i64]> {
        self.values.get(..self.length)
    }
}

impl From<Vec<u32>> for ScipRangeRecord {
    fn from(values: Vec<u32>) -> Self {
        let mut range = Self::default();
        values
            .into_iter()
            .for_each(|value| range.push(value.into()));
        range
    }
}

/// Unvalidated symbol description and outgoing relationships.
#[derive(Debug, Deserialize)]
pub struct ScipSymbolRecord<'a> {
    #[serde(borrow)]
    pub symbol: Cow<'a, str>,
    #[serde(default, borrow)]
    pub display_name: Cow<'a, str>,
    #[serde(default, borrow)]
    pub kind: Option<ScipKindRecord<'a>>,
    #[serde(default, borrow)]
    pub relationships: Vec<ScipRelationshipRecord<'a>>,
}

impl<'a> ScipSymbolRecord<'a> {
    fn decode(mut message: Message<'a>) -> Result<Self, WireError> {
        let mut symbol = "";
        let mut display_name = "";
        let mut kind = 0;
        let mut relationships = Vec::new();
        while let Some((number, value)) = message.next_field()? {
            match (number, value) {
                (field::symbol_information::SYMBOL, Value::Message(text)) => {
                    symbol = text.text()?
                }
                (field::symbol_information::DISPLAY_NAME, Value::Message(text)) => {
                    display_name = text.text()?;
                }
                (field::symbol_information::KIND, Value::Varint(value)) => kind = int32(value),
                (field::symbol_information::RELATIONSHIPS, Value::Message(relationship)) => {
                    relationships.push(ScipRelationshipRecord::decode(relationship)?);
                }
                _ => {}
            }
        }
        Ok(Self {
            symbol: Cow::Borrowed(symbol),
            display_name: Cow::Borrowed(display_name),
            kind: Some(ScipKindRecord::Number(kind)),
            relationships,
        })
    }
}

/// Symbol kind: a schema number, or free text in JSON input.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub enum ScipKindRecord<'a> {
    Number(i64),
    #[serde(borrow)]
    Text(Cow<'a, str>),
}

/// Relationship from the enclosing symbol to another one, before validation.
#[derive(Debug, Deserialize)]
pub struct ScipRelationshipRecord<'a> {
    #[serde(borrow)]
    pub symbol: Cow<'a, str>,
    #[serde(default)]
    pub is_reference: bool,
    #[serde(default)]
    pub is_implementation: bool,
    #[serde(default)]
    pub is_type_definition: bool,
    #[serde(default)]
    pub is_definition: bool,
}

impl<'a> ScipRelationshipRecord<'a> {
    fn decode(mut message: Message<'a>) -> Result<Self, WireError> {
        let mut record = Self {
            symbol: Cow::Borrowed(""),
            is_reference: false,
            is_implementation: false,
            is_type_definition: false,
            is_definition: false,
        };
        while let Some((number, value)) = message.next_field()? {
            match (number, value) {
                (field::relationship::SYMBOL, Value::Message(text)) => {
                    record.symbol = Cow::Borrowed(text.text()?);
                }
                (number, Value::Varint(value)) => {
                    let flag = match number {
                        field::relationship::IS_REFERENCE => &mut record.is_reference,
                        field::relationship::IS_IMPLEMENTATION => &mut record.is_implementation,
                        field::relationship::IS_TYPE_DEFINITION => &mut record.is_type_definition,
                        field::relationship::IS_DEFINITION => &mut record.is_definition,
                        _ => continue,
                    };
                    *flag = value != 0;
                }
                _ => {}
            }
        }
        Ok(record)
    }
}

/// An `int32` field: the wire carries 64 bits and the specification keeps the low 32.
fn int32(value: u64) -> i64 {
    i64::from(value as i32)
}

fn u32_as_i64<'de, D: Deserializer<'de>>(deserializer: D) -> Result<i64, D::Error> {
    u32::deserialize(deserializer).map(i64::from)
}
