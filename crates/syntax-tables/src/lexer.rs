//! Character lookahead and token boundaries for external scanners.

use crate::Symbol;

/// The lookahead for bytes that are not UTF-8 (C's `TS_DECODE_ERROR`).
pub const DECODE_ERROR: i32 = -1;

const BYTE_ORDER_MARK: i32 = 0xfeff;

/// A token has no end until a scanner marks one.
const UNMARKED: usize = usize::MAX;

/// In-memory counterpart to C's `TSLexer`. Scanners can advance beyond the token end
/// recorded by [`Lexer::mark_end`] without extending the returned span.
pub struct Lexer<'a> {
    source: &'a [u8],
    position: usize,
    lookahead: i32,
    /// The length of `lookahead` in bytes, which is 0 at the end of the file.
    lookahead_size: usize,
    result_symbol: Symbol,
    token_start: usize,
    token_end: usize,
    /// A position and the column there, so that the next one on the same line is counted from it.
    column: (usize, u32),
    /// How many bytes [`Lexer::pass_to`] passed since the start of the token.
    unread: usize,
}

impl<'a> Lexer<'a> {
    /// Creates a lexer at the start of `source`.
    #[must_use]
    pub fn new(source: &'a [u8]) -> Self {
        let mut lexer = Self {
            source,
            position: 0,
            lookahead: 0,
            lookahead_size: 0,
            result_symbol: 0,
            token_start: 0,
            token_end: UNMARKED,
            column: (0, 0),
            unread: 0,
        };
        lexer.load();
        lexer
    }

    /// Current code point, or -1 for invalid UTF-8. Both NUL and end of input
    /// yield 0; [`Lexer::eof`] distinguishes them.
    #[inline(always)]
    #[must_use]
    pub fn lookahead(&self) -> i32 {
        self.lookahead
    }

    /// External token index to translate through the grammar's scanner symbol map.
    #[must_use]
    pub fn result_symbol(&self) -> Symbol {
        self.result_symbol
    }

    /// Records the token's index in the grammar's `externals` list, not its parse-table symbol.
    #[inline]
    pub fn set_result_symbol(&mut self, symbol: Symbol) {
        self.result_symbol = symbol;
    }

    /// Moves to the next character. With `skip`, the current one is blank space before the token.
    #[inline]
    pub fn advance(&mut self, skip: bool) {
        if self.lookahead_size == 0 {
            return;
        }
        self.position += self.lookahead_size;
        if skip {
            self.token_start = self.position;
        }
        self.load();
    }

    /// Consumes and returns a run of spaces and line feeds. `skip` excludes it from the token.
    #[inline]
    pub fn advance_blanks(&mut self, skip: bool) -> &'a [u8] {
        if !matches!(self.lookahead, 0x20 | 0x0a) {
            return &[];
        }
        let start = self.position;
        self.position += blank_length(self.source, start);
        if skip {
            self.token_start = self.position;
        }
        self.load();
        &self.source[start..self.position]
    }

    /// Moves on to the next byte that `ends` accepts, or to the end of the file. `ends` may accept
    /// only ASCII, so that the lexer never stops inside of a character.
    #[inline]
    pub fn advance_until(&mut self, skip: bool, ends: impl Fn(u8) -> bool) {
        let rest = &self.source[self.position..];
        let length = rest.iter().position(|&byte| ends(byte));
        let length = length.unwrap_or(rest.len());
        if length == 0 {
            return;
        }
        self.position += length;
        if skip {
            self.token_start = self.position;
        }
        self.load();
    }

    /// Jumps forward over cached lookahead without charging the parser for a second read.
    /// `position` must be at or after the current byte offset, on a character boundary.
    /// `skip` also moves the token start there.
    pub fn pass_to(&mut self, position: usize, skip: bool) {
        self.unread += position - self.position;
        if skip {
            self.token_start = position;
        }
        self.reset(position);
    }

    /// Borrows bytes from `start` up to but excluding the current character.
    /// Panics if `start` is past the current byte offset.
    #[must_use]
    pub fn read_from(&self, start: usize) -> &'a [u8] {
        &self.source[start..self.position]
    }

    /// Ends the token before the current character. A later call can extend it.
    #[inline]
    pub fn mark_end(&mut self) {
        self.token_end = self.position;
    }

    /// Whether the lexer is at the end of the file.
    #[inline]
    #[must_use]
    pub fn eof(&self) -> bool {
        self.position >= self.source.len()
    }

    /// Scanner column in characters, unlike the byte columns in syntax trees.
    /// A byte order mark at the start of the file does not count.
    pub fn get_column(&mut self) -> u32 {
        let (mut position, mut column) = self.column;
        let between = self.source.get(position..self.position);
        if between.is_none_or(|bytes| bytes.contains(&b'\n')) {
            position = self.source[..self.position]
                .iter()
                .rposition(|&byte| byte == b'\n')
                .map_or(0, |newline| newline + 1);
            column = 0;
        }
        while position < self.position {
            let (character, size) = decode(self.source, position);
            if position != 0 || character != BYTE_ORDER_MARK {
                column += 1;
            }
            position += size;
        }
        self.column = (self.position, column);
        column
    }

    /// Byte offset of the lookahead, which can be past the marked token end.
    #[inline]
    #[must_use]
    pub fn position(&self) -> usize {
        self.position
    }

    /// Repositions lookahead without changing the token boundaries.
    #[inline]
    pub fn reset(&mut self, position: usize) {
        if position != self.position {
            self.position = position;
            self.load();
        }
    }

    /// Starts a token at the current character, or after a byte order mark at the start of the file.
    #[inline]
    pub fn start(&mut self) {
        self.token_start = self.position;
        self.token_end = UNMARKED;
        self.result_symbol = 0;
        self.unread = 0;
        if self.position == 0 && self.lookahead == BYTE_ORDER_MARK {
            self.advance(true);
        }
    }

    /// Bytes read since `position`, excluding spans bypassed by [`Lexer::pass_to`].
    #[inline]
    #[must_use]
    pub fn read_since(&self, position: usize) -> usize {
        self.position - position - self.unread
    }

    /// Returns the token's half-open byte span. An unmarked token ends at the
    /// lookahead; skipping past a marked end yields an empty token at that end.
    #[inline]
    #[must_use]
    pub fn finish(&self) -> (usize, usize) {
        let end = match self.token_end {
            UNMARKED => self.position,
            end => end,
        };
        (self.token_start.min(end), end)
    }

    #[inline(always)]
    fn load(&mut self) {
        match self.source.get(self.position) {
            Some(&byte) if byte < 0x80 => {
                self.lookahead = i32::from(byte);
                self.lookahead_size = 1;
            }
            Some(_) => (self.lookahead, self.lookahead_size) = decode(self.source, self.position),
            None => (self.lookahead, self.lookahead_size) = (0, 0),
        }
    }
}

/// How many bytes from `position` on are spaces or line feeds.
#[inline]
pub(crate) fn blank_length(source: &[u8], position: usize) -> usize {
    let bytes = &source[position..];
    let mut length = 0;
    while let Some(&word) = bytes[length..].first_chunk() {
        let word = u64::from_le_bytes(word);
        // Sets the highest bit of each byte that is not `byte`.
        let differs = |byte| {
            let difference = word ^ u64::from_le_bytes([byte; 8]);
            let low = u64::from_le_bytes([0x7f; 8]);
            (((difference & low) + low) | difference) & !low
        };
        let others = differs(b' ') & differs(b'\n');
        if others != 0 {
            return length + others.trailing_zeros() as usize / 8;
        }
        length += 8;
        length += wide_blank_length(&bytes[length..]);
    }
    let rest = bytes[length..].iter();
    length + rest.take_while(|byte| matches!(byte, b' ' | b'\n')).count()
}

/// The length of the blocks at the start of `bytes` that have only spaces and line feeds.
#[inline]
fn wide_blank_length(bytes: &[u8]) -> usize {
    let (blocks, _) = bytes.as_chunks::<32>();
    let is_blank = |block: &&[u8; 32]| {
        let is_blank = |blank, &byte| blank & ((byte == b' ') | (byte == b'\n'));
        block.iter().fold(true, is_blank)
    };
    blocks.iter().take_while(is_blank).count() * 32
}

/// The offset of the first character after a byte order mark at the start of `source`.
#[must_use]
pub fn skip_byte_order_mark(source: &[u8]) -> usize {
    if source.starts_with("\u{feff}".as_bytes()) {
        3
    } else {
        0
    }
}

/// Reads the character at `position`, which must be in `source`. Returns it with its length in
/// bytes. A byte that starts no valid character is [`DECODE_ERROR`], with length 1.
#[inline(never)]
pub(crate) fn decode(source: &[u8], position: usize) -> (i32, usize) {
    let bytes = &source[position..source.len().min(position + 4)];
    let width = match bytes[0] {
        0..=0x7f => return (i32::from(bytes[0]), 1),
        0xc2..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xf4 => 4,
        _ => return (DECODE_ERROR, 1),
    };
    let text = bytes.get(..width).map(std::str::from_utf8);
    match text {
        Some(Ok(text)) => (
            text.chars().next().map_or(DECODE_ERROR, |c| c as i32),
            width,
        ),
        _ => (DECODE_ERROR, 1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_utf8_is_read_byte_by_byte() {
        // An overlong form, a surrogate, a value above U+10FFFF, a lone continuation byte and a
        // character that the end of the file cuts off.
        for bytes in [
            &b"\xc0\x80"[..],
            b"\xed\xa0\x80",
            b"\xf4\x90\x80\x80",
            b"\x80",
            b"\xe2\x82",
        ] {
            let mut lexer = Lexer::new(bytes);
            for _ in bytes {
                assert_eq!(lexer.lookahead(), DECODE_ERROR, "{bytes:?}");
                lexer.advance(false);
            }
            assert!(lexer.eof());
            assert_eq!(lexer.lookahead(), 0);
        }
    }

    #[test]
    fn advance_blanks_moves_to_where_advance_does() {
        for count in 0..80 {
            for (blanks, after) in [(" ", ""), (" ", "\t "), ("\n  ", "é"), ("  \n", "\r\n")] {
                let source = blanks.repeat(count) + after;
                for skip in [false, true] {
                    // A character that is not skipped comes first, and is part of the token.
                    let source = format!("a{source}");
                    let mut lexer = Lexer::new(source.as_bytes());
                    let mut one_by_one = Lexer::new(source.as_bytes());
                    lexer.advance(false);
                    one_by_one.advance(false);
                    while matches!(one_by_one.lookahead(), 0x20 | 0x0a) {
                        one_by_one.advance(skip);
                    }
                    assert_eq!(lexer.advance_blanks(skip), blanks.repeat(count).as_bytes());
                    assert_eq!(lexer.position(), one_by_one.position(), "{source:?}");
                    assert_eq!(lexer.lookahead(), one_by_one.lookahead());
                    assert_eq!(lexer.finish(), one_by_one.finish());
                    assert_eq!(lexer.advance_blanks(skip), b"");
                }
            }
        }
    }

    #[test]
    fn advance_until_moves_to_where_advance_does() {
        for source in [
            &b"a"[..],
            b"ab*",
            b"a*",
            "aé€b*c".as_bytes(),
            b"a\xe2\x82*",
            b"a\0b",
        ] {
            for skip in [false, true] {
                let mut lexer = Lexer::new(source);
                let mut one_by_one = Lexer::new(source);
                lexer.advance(false);
                one_by_one.advance(false);
                while !one_by_one.eof() && one_by_one.lookahead() != i32::from(b'*') {
                    one_by_one.advance(skip);
                }
                lexer.advance_until(skip, |byte| byte == b'*');
                assert_eq!(lexer.position(), one_by_one.position(), "{source:?}");
                assert_eq!(lexer.lookahead(), one_by_one.lookahead());
                assert_eq!(lexer.finish(), one_by_one.finish(), "{source:?}");
            }
        }
    }

    #[test]
    fn columns_count_characters() {
        let source = "\u{feff}é€\n\u{10348}ab\nx";
        let mut lexer = Lexer::new(source.as_bytes());
        let mut columns = Vec::new();
        while !lexer.eof() {
            columns.push(lexer.get_column());
            lexer.advance(false);
        }
        assert_eq!(columns, [0, 0, 1, 2, 0, 1, 2, 3, 0]);
        // Moving back to an earlier line, and forward past one, starts the count again.
        for (position, column) in [(5, 1), (14, 2), (8, 2), (16, 0)] {
            lexer.reset(position);
            assert_eq!(lexer.get_column(), column, "{position}");
        }
    }

    #[test]
    fn a_token_that_ends_before_skipped_space_is_empty() {
        let mut lexer = Lexer::new(b"  x");
        lexer.start();
        lexer.mark_end();
        lexer.advance(true);
        lexer.advance(true);
        assert_eq!(lexer.finish(), (0, 0));
        lexer.start();
        lexer.advance(false);
        assert_eq!(lexer.finish(), (2, 3));
    }
}
