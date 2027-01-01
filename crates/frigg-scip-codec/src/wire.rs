//! Protobuf wire format primitives: varints, tags, and length-delimited values.
//!
//! The index scanner checks field lengths against the entire payload without loading
//! the bodies. Once inside a document, each nested message bounds its own fields:
//! bytes in a sibling cannot satisfy a truncated value.

use std::ops::Range;

use thiserror::Error;

const VARINT: u8 = 0;
const FIXED64: u8 = 1;
const LENGTH_DELIMITED: u8 = 2;
const FIXED32: u8 = 5;

/// Wire errors use absolute offsets even within nested messages.
#[derive(Debug, Error, Clone, Copy, PartialEq, Eq)]
#[error("{reason} at byte {offset}")]
pub struct WireError {
    pub offset: usize,
    pub reason: WireErrorReason,
}

#[derive(Debug, Error, Clone, Copy, PartialEq, Eq)]
pub enum WireErrorReason {
    #[error("message ends in the middle of a value")]
    Truncated,
    #[error("varint is longer than 64 bits")]
    VarintOverflow,
    #[error("field number is zero or too large")]
    InvalidFieldNumber,
    #[error("wire type is not supported")]
    InvalidWireType,
    #[error("string is not valid UTF-8")]
    InvalidUtf8,
}

/// `Fixed` skips both fixed-width wire types without decoding their values.
#[derive(Debug, Clone, Copy)]
pub(super) enum Value<'a> {
    Varint(u64),
    Message(Message<'a>),
    Fixed,
}

enum Head {
    Varint(u64),
    Bytes { length: u64, is_message: bool },
}

/// Bytes of one message (or string) together with their offset in the whole payload.
#[derive(Debug, Clone, Copy)]
pub(super) struct Message<'a> {
    bytes: &'a [u8],
    offset: usize,
}

impl<'a> Message<'a> {
    /// Upper bound for the tag and length or value: two ten-byte varints.
    pub(super) const MAX_HEAD: usize = 20;

    pub(super) fn new(bytes: &'a [u8], offset: usize) -> Self {
        Self { bytes, offset }
    }

    pub(super) fn text(self) -> Result<&'a str, WireError> {
        std::str::from_utf8(self.bytes).map_err(|error| WireError {
            offset: self.offset + error.valid_up_to(),
            reason: WireErrorReason::InvalidUtf8,
        })
    }

    pub(super) fn is_empty(self) -> bool {
        self.bytes.is_empty()
    }

    /// Reads the next field and its number, or `None` at the end of the message.
    pub(super) fn next_field(&mut self) -> Result<Option<(u32, Value<'a>)>, WireError> {
        if self.bytes.is_empty() {
            return Ok(None);
        }
        let (number, head) = self.head()?;
        let value = match head {
            Head::Varint(value) => Value::Varint(value),
            Head::Bytes { length, is_message } => {
                let body = self.take(length)?;
                if is_message {
                    Value::Message(body)
                } else {
                    Value::Fixed
                }
            }
        };
        Ok(Some((number, value)))
    }

    /// Locates a field from its header alone, checking the body against `payload_end`.
    /// Returns the field number, absolute body range and length-delimited flag.
    /// Varints are part of the header and have an empty body range.
    pub(super) fn locate_field(
        mut self,
        payload_end: usize,
    ) -> Result<(u32, Range<usize>, bool), WireError> {
        let (number, head) = self.head()?;
        let start = self.offset;
        let Head::Bytes { length, is_message } = head else {
            return Ok((number, start..start, false));
        };
        let end = usize::try_from(length)
            .ok()
            .and_then(|length| start.checked_add(length))
            .filter(|end| *end <= payload_end)
            .ok_or_else(|| self.error(WireErrorReason::Truncated))?;
        Ok((number, start..end, is_message))
    }

    fn head(&mut self) -> Result<(u32, Head), WireError> {
        let start = self.offset;
        let tag = self.varint()?;
        // A tag is a 32-bit value: 29 bits of field number, then 3 bits of wire type.
        let number = u32::try_from(tag)
            .map(|tag| tag >> 3)
            .ok()
            .filter(|number| *number != 0)
            .ok_or(WireError {
                offset: start,
                reason: WireErrorReason::InvalidFieldNumber,
            })?;
        let fixed = |length| Head::Bytes {
            length,
            is_message: false,
        };
        let head = match (tag & 0b111) as u8 {
            VARINT => Head::Varint(self.varint()?),
            LENGTH_DELIMITED => Head::Bytes {
                length: self.varint()?,
                is_message: true,
            },
            FIXED64 => fixed(8),
            FIXED32 => fixed(4),
            // Groups (3 and 4) cannot appear in a proto3 schema such as SCIP; 6 and 7 are unassigned.
            _ => {
                return Err(WireError {
                    offset: start,
                    reason: WireErrorReason::InvalidWireType,
                });
            }
        };
        Ok((number, head))
    }

    /// Reads one varint of at most ten bytes. Advance only on success so errors
    /// point to the start of the malformed value.
    pub(super) fn varint(&mut self) -> Result<u64, WireError> {
        let mut value = 0u64;
        for (index, byte) in self.bytes.iter().copied().take(10).enumerate() {
            // The tenth byte carries bit 63 only.
            if index == 9 && byte > 1 {
                break;
            }
            value |= u64::from(byte & 0x7f) << (7 * index);
            if byte & 0x80 == 0 {
                self.bytes = &self.bytes[index + 1..];
                self.offset += index + 1;
                return Ok(value);
            }
        }
        Err(self.error(if self.bytes.len() < 10 {
            WireErrorReason::Truncated
        } else {
            WireErrorReason::VarintOverflow
        }))
    }

    fn take(&mut self, length: u64) -> Result<Message<'a>, WireError> {
        let (taken, rest) = usize::try_from(length)
            .ok()
            .and_then(|length| self.bytes.split_at_checked(length))
            .ok_or_else(|| self.error(WireErrorReason::Truncated))?;
        let message = Message {
            bytes: taken,
            offset: self.offset,
        };
        self.bytes = rest;
        self.offset += taken.len();
        Ok(message)
    }

    fn error(&self, reason: WireErrorReason) -> WireError {
        WireError {
            offset: self.offset,
            reason,
        }
    }
}

pub(super) fn put_varint(out: &mut Vec<u8>, mut value: u64) {
    while value > 0x7f {
        out.push((value & 0x7f) as u8 | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

/// Appends an integer, enum, or bool field, leaving out zero as proto3 does.
pub(super) fn put_number(out: &mut Vec<u8>, field: u32, value: u64) {
    if value != 0 {
        put_varint(out, u64::from(field << 3 | u32::from(VARINT)));
        put_varint(out, value);
    }
}

/// Appends a string field, leaving out the empty string as proto3 does.
pub(super) fn put_text(out: &mut Vec<u8>, field: u32, text: &str) {
    if !text.is_empty() {
        put_length_prefix(out, field, text.len());
        out.extend_from_slice(text.as_bytes());
    }
}

/// Appends the tag and length that precede `length` bytes of a message, string, or packed list.
pub(super) fn put_length_prefix(out: &mut Vec<u8>, field: u32, length: usize) {
    put_varint(out, u64::from(field << 3 | u32::from(LENGTH_DELIMITED)));
    put_varint(out, length as u64);
}

/// Appends a nested message that `encode` writes; its length is filled in afterwards.
pub(super) fn put_message(out: &mut Vec<u8>, field: u32, encode: impl FnOnce(&mut Vec<u8>)) {
    let start = out.len();
    encode(out);
    let body = out.len();
    put_length_prefix(out, field, body - start);
    // In-place rotation avoids a second buffer for the nested message.
    out[start..].rotate_left(body - start);
}
