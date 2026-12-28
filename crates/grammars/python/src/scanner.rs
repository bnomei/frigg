//! The external scanner of the Python grammar: line breaks, indentation and strings.
//!
//! Translated from the `scanner.c` named in `UPSTREAM`. The translation is Mesquite's
//! (<https://github.com/mesa-hills-research/mesquite>, commit 757dd83, MIT).

use std::ops::Range;

use frigg_syntax_tables::{ExternalScanner, Lexer, SERIALIZATION_BUFFER_SIZE};

// Indices in the grammar's external token array. COMMENT (7) serves only as a
// parser sentinel. The scanner neither checks nor returns it.
const NEWLINE: usize = 0;
const INDENT: usize = 1;
const DEDENT: usize = 2;
const STRING_START: usize = 3;
const STRING_CONTENT: usize = 4;
const ESCAPE_INTERPOLATION: usize = 5;
const STRING_END: usize = 6;
const CLOSE_PAREN: usize = 8;
const CLOSE_BRACKET: usize = 9;
const CLOSE_BRACE: usize = 10;
const EXCEPT: usize = 11;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Delimiter {
    flags: u8,
}

impl Delimiter {
    const SINGLE_QUOTE: u8 = 1 << 0;
    const DOUBLE_QUOTE: u8 = 1 << 1;
    const BACK_QUOTE: u8 = 1 << 2;
    const RAW: u8 = 1 << 3;
    const FORMAT: u8 = 1 << 4;
    const TRIPLE: u8 = 1 << 5;
    const BYTES: u8 = 1 << 6;

    fn is_format(self) -> bool {
        self.flags & Self::FORMAT != 0
    }

    fn is_raw(self) -> bool {
        self.flags & Self::RAW != 0
    }

    fn is_triple(self) -> bool {
        self.flags & Self::TRIPLE != 0
    }

    fn is_bytes(self) -> bool {
        self.flags & Self::BYTES != 0
    }

    fn end_character(self) -> i32 {
        if self.flags & Self::SINGLE_QUOTE != 0 {
            i32::from(b'\'')
        } else if self.flags & Self::DOUBLE_QUOTE != 0 {
            i32::from(b'"')
        } else if self.flags & Self::BACK_QUOTE != 0 {
            i32::from(b'`')
        } else {
            0
        }
    }
}

/// The indentation and the strings around this place.
struct Scanner {
    indents: Vec<u16>,
    delimiters: Vec<Delimiter>,
    inside_interpolated_string: bool,
    /// The last run of comment lines, from its first `#` to the line after the last comment. The
    /// parser asks for a token before each comment, and all of them need the indentation after the
    /// run. This is no state of the scanner, because it depends only on the file.
    comments: Range<usize>,
}

impl Default for Scanner {
    fn default() -> Self {
        Self {
            indents: vec![0],
            delimiters: Vec::new(),
            inside_interpolated_string: false,
            comments: 0..0,
        }
    }
}

impl ExternalScanner for Scanner {
    fn scan(&mut self, lexer: &mut Lexer<'_>, valid_symbols: &[bool]) -> bool {
        let error_recovery_mode = valid_symbols[STRING_CONTENT] && valid_symbols[INDENT];
        let within_brackets = valid_symbols[CLOSE_BRACE]
            || valid_symbols[CLOSE_PAREN]
            || valid_symbols[CLOSE_BRACKET];

        if valid_symbols[ESCAPE_INTERPOLATION]
            && let Some(delimiter) = self.delimiters.last()
            && delimiter.is_format()
            && (lexer.lookahead() == i32::from(b'{') || lexer.lookahead() == i32::from(b'}'))
            && !error_recovery_mode
        {
            lexer.mark_end();
            let brace = lexer.lookahead();
            lexer.advance(false);
            if lexer.lookahead() != brace {
                return false;
            }
            lexer.advance(false);
            lexer.mark_end();
            lexer.set_result_symbol(ESCAPE_INTERPOLATION as u16);
            return true;
        }

        if valid_symbols[STRING_CONTENT]
            && let Some(&delimiter) = self.delimiters.last()
            && !error_recovery_mode
        {
            let end_char = delimiter.end_character();
            // C's `advanced_once` is always false here because both paths in
            // the interpolation escape branch return immediately after setting
            // it.
            let mut has_content = false;
            while lexer.lookahead() != 0 {
                if (lexer.lookahead() == i32::from(b'{') || lexer.lookahead() == i32::from(b'}'))
                    && delimiter.is_format()
                {
                    lexer.mark_end();
                    lexer.set_result_symbol(STRING_CONTENT as u16);
                    return has_content;
                }
                if lexer.lookahead() == i32::from(b'\\') {
                    if delimiter.is_raw() {
                        // Raw escapes do not set has_content, just as in C.
                        lexer.advance(false);
                        if lexer.lookahead() == delimiter.end_character()
                            || lexer.lookahead() == i32::from(b'\\')
                        {
                            lexer.advance(false);
                        }
                        if lexer.lookahead() == i32::from(b'\r') {
                            lexer.advance(false);
                            if lexer.lookahead() == i32::from(b'\n') {
                                lexer.advance(false);
                            }
                        } else if lexer.lookahead() == i32::from(b'\n') {
                            lexer.advance(false);
                        }
                        continue;
                    }
                    if delimiter.is_bytes() {
                        lexer.mark_end();
                        lexer.advance(false);
                        if lexer.lookahead() == i32::from(b'N')
                            || lexer.lookahead() == i32::from(b'u')
                            || lexer.lookahead() == i32::from(b'U')
                        {
                            // These are not escape sequences in bytes strings.
                            lexer.advance(false);
                        } else {
                            lexer.set_result_symbol(STRING_CONTENT as u16);
                            return has_content;
                        }
                    } else {
                        lexer.mark_end();
                        lexer.set_result_symbol(STRING_CONTENT as u16);
                        return has_content;
                    }
                } else if lexer.lookahead() == end_char {
                    if delimiter.is_triple() {
                        lexer.mark_end();
                        lexer.advance(false);
                        if lexer.lookahead() == end_char {
                            lexer.advance(false);
                            if lexer.lookahead() == end_char {
                                if has_content {
                                    lexer.set_result_symbol(STRING_CONTENT as u16);
                                } else {
                                    lexer.advance(false);
                                    lexer.mark_end();
                                    self.delimiters.pop();
                                    lexer.set_result_symbol(STRING_END as u16);
                                    self.inside_interpolated_string = false;
                                }
                                return true;
                            }
                            lexer.mark_end();
                            lexer.set_result_symbol(STRING_CONTENT as u16);
                            return true;
                        }
                        lexer.mark_end();
                        lexer.set_result_symbol(STRING_CONTENT as u16);
                        return true;
                    }
                    if has_content {
                        lexer.set_result_symbol(STRING_CONTENT as u16);
                    } else {
                        lexer.advance(false);
                        self.delimiters.pop();
                        lexer.set_result_symbol(STRING_END as u16);
                        self.inside_interpolated_string = false;
                    }
                    lexer.mark_end();
                    return true;
                } else if lexer.lookahead() == i32::from(b'\n')
                    && has_content
                    && !delimiter.is_triple()
                {
                    return false;
                }
                lexer.advance(false);
                has_content = true;
            }
        }

        lexer.mark_end();

        let mut found_end_of_line = false;
        let mut indent_length = 0u16;
        let mut first_comment_indent_length = -1i32;
        let mut first_comment = None;
        loop {
            if lexer.lookahead() == i32::from(b'\n') {
                found_end_of_line = true;
                indent_length = 0;
                lexer.advance(true);
            } else if lexer.lookahead() == i32::from(b' ') {
                indent_length = indent_length.wrapping_add(1);
                lexer.advance(true);
            } else if lexer.lookahead() == i32::from(b'\r')
                || lexer.lookahead() == i32::from(b'\x0c')
            {
                indent_length = 0;
                lexer.advance(true);
            } else if lexer.lookahead() == i32::from(b'\t') {
                indent_length = indent_length.wrapping_add(8);
                lexer.advance(true);
            } else if lexer.lookahead() == i32::from(b'#')
                && (valid_symbols[INDENT]
                    || valid_symbols[DEDENT]
                    || valid_symbols[NEWLINE]
                    || valid_symbols[EXCEPT])
            {
                // An inline comment must not generate an indent/dedent token.
                if !found_end_of_line {
                    return false;
                }
                if first_comment_indent_length == -1 {
                    first_comment_indent_length = i32::from(indent_length);
                }
                if self.comments.contains(&lexer.position()) {
                    lexer.pass_to(self.comments.end, true);
                } else {
                    let first = *first_comment.get_or_insert(lexer.position());
                    while lexer.lookahead() != 0 && lexer.lookahead() != i32::from(b'\n') {
                        lexer.advance(true);
                    }
                    lexer.advance(true);
                    self.comments = first..lexer.position();
                }
                indent_length = 0;
            } else if lexer.lookahead() == i32::from(b'\\') {
                lexer.advance(true);
                if lexer.lookahead() == i32::from(b'\r') {
                    lexer.advance(true);
                }
                if lexer.lookahead() == i32::from(b'\n') || lexer.eof() {
                    lexer.advance(true);
                } else {
                    return false;
                }
            } else if lexer.eof() {
                indent_length = 0;
                found_end_of_line = true;
                break;
            } else {
                break;
            }
        }

        if found_end_of_line {
            if let Some(&current_indent_length) = self.indents.last() {
                if valid_symbols[INDENT] && indent_length > current_indent_length {
                    self.indents.push(indent_length);
                    lexer.set_result_symbol(INDENT as u16);
                    return true;
                }

                let next_tok_is_string_start = lexer.lookahead() == i32::from(b'"')
                    || lexer.lookahead() == i32::from(b'\'')
                    || lexer.lookahead() == i32::from(b'`');

                if (valid_symbols[DEDENT]
                    || (!valid_symbols[NEWLINE]
                        && !(valid_symbols[STRING_START] && next_tok_is_string_start)
                        && !within_brackets))
                    && indent_length < current_indent_length
                    && !self.inside_interpolated_string
                    // Wait to dedent until comments indented to the current
                    // block have been consumed by the internal lexer.
                    && first_comment_indent_length < i32::from(current_indent_length)
                {
                    self.indents.pop();
                    lexer.set_result_symbol(DEDENT as u16);
                    return true;
                }
            }

            if valid_symbols[NEWLINE] && !error_recovery_mode {
                lexer.set_result_symbol(NEWLINE as u16);
                return true;
            }
        }

        if first_comment_indent_length == -1 && valid_symbols[STRING_START] {
            let mut delimiter = Delimiter::default();
            let mut has_flags = false;
            while lexer.lookahead() != 0 {
                if lexer.lookahead() == i32::from(b'f')
                    || lexer.lookahead() == i32::from(b'F')
                    || lexer.lookahead() == i32::from(b't')
                    || lexer.lookahead() == i32::from(b'T')
                {
                    delimiter.flags |= Delimiter::FORMAT;
                } else if lexer.lookahead() == i32::from(b'r')
                    || lexer.lookahead() == i32::from(b'R')
                {
                    delimiter.flags |= Delimiter::RAW;
                } else if lexer.lookahead() == i32::from(b'b')
                    || lexer.lookahead() == i32::from(b'B')
                {
                    delimiter.flags |= Delimiter::BYTES;
                } else if lexer.lookahead() != i32::from(b'u')
                    && lexer.lookahead() != i32::from(b'U')
                {
                    break;
                }
                has_flags = true;
                lexer.advance(false);
            }

            if lexer.lookahead() == i32::from(b'`') {
                delimiter.flags |= Delimiter::BACK_QUOTE;
                lexer.advance(false);
                lexer.mark_end();
            } else if lexer.lookahead() == i32::from(b'\'') || lexer.lookahead() == i32::from(b'"')
            {
                let quote = lexer.lookahead();
                delimiter.flags |= if quote == i32::from(b'\'') {
                    Delimiter::SINGLE_QUOTE
                } else {
                    Delimiter::DOUBLE_QUOTE
                };
                lexer.advance(false);
                lexer.mark_end();
                if lexer.lookahead() == quote {
                    lexer.advance(false);
                    if lexer.lookahead() == quote {
                        lexer.advance(false);
                        lexer.mark_end();
                        delimiter.flags |= Delimiter::TRIPLE;
                    }
                }
            }

            if delimiter.end_character() != 0 {
                self.delimiters.push(delimiter);
                lexer.set_result_symbol(STRING_START as u16);
                self.inside_interpolated_string = delimiter.is_format();
                return true;
            }
            if has_flags {
                return false;
            }
        }

        false
    }

    fn serialize(&mut self, buffer: &mut [u8]) -> usize {
        let delimiter_count = self.delimiters.len().min(usize::from(u8::MAX));
        buffer[0] = u8::from(self.inside_interpolated_string);
        buffer[1] = delimiter_count as u8;
        for (slot, delimiter) in buffer[2..2 + delimiter_count]
            .iter_mut()
            .zip(&self.delimiters)
        {
            *slot = delimiter.flags;
        }
        let mut size = 2 + delimiter_count;
        for &indent in self.indents.iter().skip(1) {
            // C checks only size < 1024. With an odd delimiter count it can
            // write one byte past the buffer. Avoid that undefined behavior by
            // writing only complete u16 values that fit in the supplied slice.
            if size >= SERIALIZATION_BUFFER_SIZE || size + 2 > buffer.len() {
                break;
            }
            buffer[size..size + 2].copy_from_slice(&indent.to_le_bytes());
            size += 2;
        }
        size
    }

    fn deserialize(&mut self, buffer: &[u8]) {
        self.delimiters.clear();
        self.indents.clear();
        self.indents.push(0);

        // In C an empty buffer leaves inside_interpolated_string unchanged.
        // In particular, it is not derived from the restored delimiter stack.
        if !buffer.is_empty() {
            self.inside_interpolated_string = buffer[0] != 0;
            let delimiter_count = usize::from(buffer[1]);
            let end = 2 + delimiter_count;
            self.delimiters
                .extend(buffer[2..end].iter().map(|&flags| Delimiter { flags }));
            for &pair in buffer[end..].as_chunks::<2>().0 {
                self.indents.push(u16::from_le_bytes(pair));
            }
        }
    }
}

pub(crate) fn create() -> Box<dyn ExternalScanner> {
    Box::<Scanner>::default()
}
