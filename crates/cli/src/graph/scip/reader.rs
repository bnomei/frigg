//! Borrowing SCIP reader that decodes one record at a time.
//!
//! [`ScipIndexReader`] walks the documents of a payload and [`ScipDocumentReader`] walks the
//! occurrences and symbols of one document. Nothing is collected on the way, so the caller decides
//! what stays in memory. Fields that Frigg does not use are skipped by length.
//!
//! The record types also deserialize from Frigg's JSON input format, which spells the same fields.

use std::borrow::Cow;

use serde::{Deserialize, Deserializer};

use super::field;
use super::wire::{Message, Value, WireError};

/// Walks the documents of a protobuf SCIP index.
pub(crate) struct ScipIndexReader<'a> {
    index: Message<'a>,
}

impl<'a> ScipIndexReader<'a> {
    pub(crate) fn new(payload: &'a [u8]) -> Self {
        Self {
            index: Message::new(payload),
        }
    }
}

impl<'a> Iterator for ScipIndexReader<'a> {
    type Item = Result<ScipDocumentReader<'a>, WireError>;

    fn next(&mut self) -> Option<Self::Item> {
        next_message(&mut self.index, field::index::DOCUMENTS)
            .map(|document| document.map(|body| ScipDocumentReader { body }))
    }
}

/// One document of a SCIP index, not decoded yet.
#[derive(Clone, Copy)]
pub(crate) struct ScipDocumentReader<'a> {
    body: Message<'a>,
}

impl<'a> ScipDocumentReader<'a> {
    /// The document path. Indexers may write it after the records it applies to.
    pub(crate) fn relative_path(self) -> Result<&'a str, WireError> {
        let mut body = self.body;
        let mut path = "";
        while let Some((number, value)) = body.next_field()? {
            if let (field::document::RELATIVE_PATH, Value::Message(text)) = (number, value) {
                path = text.text()?;
            }
        }
        Ok(path)
    }

    pub(crate) fn occurrences(
        self,
    ) -> impl Iterator<Item = Result<ScipOccurrenceRecord<'a>, WireError>> {
        let mut body = self.body;
        std::iter::from_fn(move || next_message(&mut body, field::document::OCCURRENCES))
            .map(|message| ScipOccurrenceRecord::decode(message?))
    }

    pub(crate) fn symbols(self) -> impl Iterator<Item = Result<ScipSymbolRecord<'a>, WireError>> {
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

/// A symbol at a place in a document, as the file states it and before validation.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct ScipOccurrenceRecord<'a> {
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

/// Range numbers of an occurrence. A valid range has three or four, so only those are kept.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(from = "Vec<u32>")]
pub(crate) struct ScipRangeRecord {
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

    /// The numbers of a range with at most four of them, or `None` for a longer list.
    pub(crate) fn values(&self) -> Option<&[i64]> {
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

/// What a document says about a symbol, before validation.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct ScipSymbolRecord<'a> {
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
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub(crate) enum ScipKindRecord<'a> {
    Number(i64),
    #[serde(borrow)]
    Text(Cow<'a, str>),
}

/// Relationship from the enclosing symbol to another one, before validation.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct ScipRelationshipRecord<'a> {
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
