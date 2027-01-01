//! Encodes a [`Grammar`] as `tables.bin` for `frigg-syntax-tables`. Its decoder
//! reads sections in order and borrows fixed-width records directly from the blob.

use crate::Result;
use crate::grammar::{Grammar, ParseAction};
use crate::lex_table::LexTable;
use crate::lexer::Lexer;

/// Must match `frigg_syntax_tables::BLOB_FORMAT_VERSION`, independent of the grammar ABI.
const FORMAT_VERSION: u32 = 3;

pub(crate) fn write_tables(grammar: &Grammar) -> Result<Vec<u8>> {
    let mut out = Writer(b"TSPORTTB".to_vec());
    out.u32(FORMAT_VERSION);

    out.tag(b"HEAD");
    out.u32(grammar.abi_version);
    for count in [
        grammar.symbol_count,
        grammar.alias_count,
        grammar.token_count,
        grammar.external_token_count,
        grammar.state_count,
        grammar.large_state_count,
        grammar.production_id_count,
        grammar.field_count,
    ] {
        out.count(count)?;
    }
    out.short(grammar.max_alias_sequence_length)?;
    out.u16(grammar.keyword_capture_token);
    out.short(grammar.max_reserved_word_set_size)?;
    out.count(grammar.supertype_symbols.len())?;
    out.flag(grammar.keyword_lexer.is_some());
    out.flag(grammar.has_scanner);

    out.tag(b"NAME");
    out.optional_string(grammar.name.as_deref())?;
    out.flag(grammar.metadata.is_some());
    out.0.extend(grammar.metadata.iter().flatten());

    // Each 64-symbol group stores a presence bitmap and the count of preceding nonzero entries.
    let mut words = Vec::new();
    let mut values = Vec::new();
    for row in grammar.parse_table.chunks(grammar.symbol_count) {
        for group in row.chunks(64) {
            let rank = values.len();
            let mut bits = 0u64;
            for (bit, value) in group.iter().enumerate().filter(|(_, value)| **value != 0) {
                bits |= 1 << bit;
                values.push(*value);
            }
            words.push((bits, rank));
        }
    }
    out.tag(b"PTBL");
    out.list(&words, |out, (bits, rank)| {
        out.0.extend(bits.to_le_bytes());
        out.count(*rank)
    })?;
    out.shorts(&values)?;
    out.tag(b"SPTB");
    out.shorts(&grammar.small_parse_table)?;
    out.tag(b"SPTM");
    out.list(&grammar.small_parse_table_map, |out, offset| {
        out.u32(*offset);
        Ok(())
    })?;
    out.tag(b"PACT");
    out.list(&grammar.parse_actions, |out, action| {
        out.0.extend(encode_action(*action));
        Ok(())
    })?;

    out.tag(b"SYMN");
    out.list(&grammar.symbol_names, |out, name| out.string(name))?;
    out.tag(b"FLDN");
    out.list(&grammar.field_names, |out, name| {
        out.optional_string(name.as_deref())
    })?;
    out.tag(b"FMSL");
    out.list(&grammar.field_map_slices, Writer::pair)?;
    out.tag(b"FMEN");
    out.list(&grammar.field_map_entries, |out, entry| {
        out.u16(entry.field_id);
        out.0.push(entry.child_index);
        out.flag(entry.inherited);
        Ok(())
    })?;
    out.tag(b"SYMD");
    out.list(&grammar.symbol_metadata, |out, metadata| {
        out.0.push(
            u8::from(metadata.visible)
                | u8::from(metadata.named) << 1
                | u8::from(metadata.supertype) << 2,
        );
        Ok(())
    })?;
    out.tag(b"PSYM");
    out.shorts(&grammar.public_symbol_map)?;
    out.tag(b"ALMP");
    out.shorts(&grammar.alias_map)?;
    out.tag(b"ALSQ");
    out.shorts(&grammar.alias_sequences)?;
    out.tag(b"LEXM");
    out.list(&grammar.lex_modes, |out, mode| {
        for value in mode {
            out.u16(*value);
        }
        Ok(())
    })?;
    out.tag(b"EXTS");
    out.list(&grammar.external_states, |out, valid| {
        out.flag(*valid);
        Ok(())
    })?;
    out.shorts(&grammar.external_symbol_map)?;
    out.tag(b"PRIM");
    out.shorts(&grammar.primary_state_ids)?;
    out.tag(b"RSVW");
    out.shorts(&grammar.reserved_words)?;
    out.tag(b"SUPT");
    out.shorts(&grammar.supertype_symbols)?;
    out.list(&grammar.supertype_map_slices, Writer::pair)?;
    out.shorts(&grammar.supertype_map_entries)?;
    out.tag(b"LEXT");
    for lexer in std::iter::once(&grammar.lexer).chain(&grammar.keyword_lexer) {
        out.lex_table(lexer, grammar)?;
    }
    out.tag(b"END.");
    Ok(out.0)
}

/// Headers and actions share the eight-byte `ParseActionEntry` layout so C's
/// action-list indices still address the same records after conversion.
fn encode_action(action: ParseAction) -> [u8; 8] {
    let record = |kind: u8, a: u8, b: u16, c: u16, d: u16| {
        let ([b0, b1], [c0, c1], [d0, d1]) = (b.to_le_bytes(), c.to_le_bytes(), d.to_le_bytes());
        [kind, a, b0, b1, c0, c1, d0, d1]
    };
    match action {
        ParseAction::Header { count, reusable } => record(0, count, u16::from(reusable), 0, 0),
        ParseAction::Shift {
            state,
            extra,
            repetition,
        } => record(1, 0, state, u16::from(extra), u16::from(repetition)),
        ParseAction::Reduce {
            symbol,
            child_count,
            dynamic_precedence,
            production_id,
        } => record(
            2,
            child_count,
            symbol,
            dynamic_precedence.cast_unsigned(),
            production_id,
        ),
        ParseAction::Accept => record(3, 0, 0, 0, 0),
        ParseAction::Recover => record(4, 0, 0, 0, 0),
    }
}

/// Little-endian output. A list is a `u32` count and then its items.
struct Writer(Vec<u8>);

impl Writer {
    fn tag(&mut self, tag: &[u8; 4]) {
        self.0.extend(tag);
    }

    fn flag(&mut self, value: bool) {
        self.0.push(u8::from(value));
    }

    fn u16(&mut self, value: u16) {
        self.0.extend(value.to_le_bytes());
    }

    fn u32(&mut self, value: u32) {
        self.0.extend(value.to_le_bytes());
    }

    fn short(&mut self, value: usize) -> Result<()> {
        let value = u16::try_from(value).map_err(|_| format!("{value} does not fit 16 bits"))?;
        self.u16(value);
        Ok(())
    }

    fn count(&mut self, value: usize) -> Result<()> {
        let value = u32::try_from(value).map_err(|_| format!("{value} does not fit 32 bits"))?;
        self.u32(value);
        Ok(())
    }

    fn string(&mut self, text: &str) -> Result<()> {
        self.count(text.len())?;
        self.0.extend(text.as_bytes());
        Ok(())
    }

    fn optional_string(&mut self, text: Option<&str>) -> Result<()> {
        self.flag(text.is_some());
        text.map_or(Ok(()), |text| self.string(text))
    }

    fn pair(&mut self, pair: &[u16; 2]) -> Result<()> {
        self.u16(pair[0]);
        self.u16(pair[1]);
        Ok(())
    }

    fn lex_table(&mut self, lexer: &Lexer, grammar: &Grammar) -> Result<()> {
        let table = LexTable::new(lexer, &grammar.character_sets)?;
        self.0.extend(table.classes);
        self.0.extend([table.end_class, table.row_shift]);
        self.shorts(&table.transitions)?;
        self.shorts(&table.accept)?;
        self.shorts(&table.wide_sets)?;
        self.list(&table.wide_offsets, |out, offset| {
            out.u32(*offset);
            Ok(())
        })?;
        self.list(&table.wide_ranges, |out, (start, end, transition)| {
            out.u32(*start);
            out.u32(*end);
            out.u16(*transition);
            Ok(())
        })
    }

    fn shorts(&mut self, values: &[u16]) -> Result<()> {
        self.list(values, |out, value| {
            out.u16(*value);
            Ok(())
        })
    }

    fn list<T>(
        &mut self,
        items: &[T],
        mut write: impl FnMut(&mut Self, &T) -> Result<()>,
    ) -> Result<()> {
        self.count(items.len())?;
        for item in items {
            write(self, item)?;
        }
        Ok(())
    }
}
