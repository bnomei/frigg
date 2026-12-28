//! The external scanner of the Kotlin grammar, translated from the `scanner.c` named in `UPSTREAM`.
//!
//! It ends statements without a semicolon, finds the `constructor` that belongs to a class header, and
//! reads strings with interpolation, nested block comments and names in backticks. Upstream took its
//! semicolons from tree-sitter-javascript and its strings and comments from tree-sitter-julia.
//!
//! Most of the work is to look ahead, past comments and annotations, for the token that decides whether
//! a statement goes on. The parser asks again before each comment, so [`Known`] keeps what was read.

use std::collections::{HashMap, HashSet};

use frigg_syntax_tables::{ExternalScanner, Lexer, SERIALIZATION_BUFFER_SIZE};

const AUTOMATIC_SEMICOLON: u16 = 0;
const MULTILINE_COMMENT: u16 = 1;
const STRING_START: u16 = 2;
const STRING_END: u16 = 3;
const STRING_CONTENT: u16 = 4;
const PRIMARY_CONSTRUCTOR_KEYWORD: u16 = 5;
const IMPORT_DOT: u16 = 6;
const INTERPOLATION_EXPRESSION_START: u16 = 7;
const INTERPOLATION_IDENTIFIER_START: u16 = 8;
/// Never found. The grammar allows it where a `by` can follow.
const BY_DELEGATION_HINT: u16 = 9;
const PRIMARY_CONSTRUCTOR_HINT: u16 = 10;
const CALLABLE_REFERENCE_QUEST: u16 = 11;
/// An empty token before a comment, after which the statement goes on.
const COMMENT_CONTINUATION_HINT: u16 = 12;
/// Never found. The grammar allows it where a `catch` or `finally` can follow.
const TRY_CLAUSE_HINT: u16 = 13;
/// Never found. The grammar allows it where the `field` of a property can follow.
const BACKING_FIELD_HINT: u16 = 14;
/// Never found. The grammar allows it after a name, which takes no `{` on the next line.
const EXPRESSION_END_HINT: u16 = 15;
const DELEGATE_START_HINT: u16 = 16;
const DELEGATE_END_HINT: u16 = 17;
const QUOTED_IDENTIFIER: u16 = 18;
/// Never found. The grammar allows it after a call, which can take a lambda on the next line.
const CALL_LAMBDA_HINT: u16 = 19;
const TOKENS: usize = 20;

/// More `$` than this before a string count as this many.
const MAX_DOLLARS: usize = 1024;
/// So many open strings fit into the saved state.
const MAX_STRINGS: usize = (SERIALIZATION_BUFFER_SIZE - 5) / 2;

/// A string that is open here.
struct OpenString {
    /// How many `$` start an interpolation. `$$"` asks for two.
    dollars: u16,
    /// Whether three quotes end it.
    triple: bool,
}

#[derive(Default)]
struct Scanner {
    /// Innermost last.
    strings: Vec<OpenString>,
    /// Whether a line break came before the comment that was just read in a class header.
    constructor_newline: bool,
    /// Whether the parser is in the delegate of a class, after `by`.
    in_delegate: bool,
    /// The length of the comment that follows a [`COMMENT_CONTINUATION_HINT`].
    comment: Option<u32>,
    known: Known,
    unclosed: Option<Unclosed>,
    unclosed_comments: UnclosedComments,
}

/// Where the stretches of code end that a look ahead has read: comments, annotations, brackets, `$` signs
/// and backslashes. It is no state of the scanner, because it depends only on the file.
#[derive(Default)]
struct Known {
    /// The stretch that starts at a position. A run of comments or annotations has many starts.
    stretches: HashMap<usize, usize>,
    /// The end of each stretch, and whether it is what the look ahead wants.
    ends: Vec<(usize, bool)>,
}

impl Known {
    fn at(&self, start: usize) -> Option<(usize, bool)> {
        self.stretches.get(&start).map(|&index| self.ends[index])
    }

    fn add(&mut self, starts: impl IntoIterator<Item = usize>, end: usize, complete: bool) {
        let index = self.ends.len();
        self.ends.push((end, complete));
        self.stretches
            .extend(starts.into_iter().map(|start| (start, index)));
    }
}

/// The rest of a file that a string with three quotes reaches without an end or an interpolation.
struct Unclosed {
    start: usize,
    end: usize,
}

/// Block comments that go on to the end of the file for Kotlin, because one inside of them has no end.
#[derive(Default)]
struct UnclosedComments {
    /// Where each has its first `*`.
    starts: HashSet<usize>,
    /// The end of the last `*/` in the file.
    last_end: usize,
}

/// The tokens that the parser allows here.
struct Valid<'a>(&'a [bool; TOKENS]);

impl Valid<'_> {
    fn has(&self, token: u16) -> bool {
        self.0[usize::from(token)]
    }

    /// Whether the parser is in a string, or recovers from an error, when it allows every token.
    fn in_string(&self) -> bool {
        self.has(STRING_CONTENT)
    }
}

/// What ends a statement, or why nothing does.
enum End {
    Token(u16),
    /// The statement goes on. `read` is whether the lexer has passed more than blank space.
    No {
        read: bool,
    },
}

pub(crate) fn create() -> Box<dyn ExternalScanner> {
    Box::new(Scanner::default())
}

impl ExternalScanner for Scanner {
    fn scan(&mut self, lexer: &mut Lexer<'_>, valid_symbols: &[bool]) -> bool {
        let valid = Valid(valid_symbols.try_into().expect("one flag for each token"));
        let Some(token) = self.token(lexer, &valid) else {
            return false;
        };
        if token == AUTOMATIC_SEMICOLON {
            self.in_delegate = false;
        }
        lexer.set_result_symbol(token);
        true
    }

    /// A byte of flags, the length of the comment if there is one, and two bytes for each string.
    fn serialize(&mut self, buffer: &mut [u8]) -> usize {
        let flags = u8::from(self.constructor_newline)
            | u8::from(self.in_delegate) << 1
            | u8::from(self.comment.is_some()) << 2;
        if flags == 0 && self.strings.is_empty() {
            return 0;
        }
        buffer[0] = flags;
        let mut size = 1;
        if let Some(length) = self.comment {
            buffer[1..5].copy_from_slice(&length.to_le_bytes());
            size = 5;
        }
        for string in &self.strings {
            let bytes = (string.dollars << 1 | u16::from(string.triple)).to_le_bytes();
            buffer[size..size + 2].copy_from_slice(&bytes);
            size += 2;
        }
        size
    }

    fn deserialize(&mut self, buffer: &[u8]) {
        self.strings.clear();
        self.comment = None;
        // Nearly always. This runs before each token.
        let Some((&flags, mut rest)) = buffer.split_first() else {
            self.constructor_newline = false;
            self.in_delegate = false;
            return;
        };
        self.constructor_newline = flags & 1 != 0;
        self.in_delegate = flags & 2 != 0;
        if flags & 4 != 0
            && let Some((length, strings)) = rest.split_first_chunk()
        {
            self.comment = Some(u32::from_le_bytes(*length));
            rest = strings;
        }
        self.strings.extend(rest.as_chunks().0.iter().map(|&bytes| {
            let value = u16::from_le_bytes(bytes);
            OpenString {
                dollars: value >> 1,
                triple: value & 1 != 0,
            }
        }));
    }
}

// C's character classes in the "C" locale, which knows only ASCII.

fn is_space(c: i32) -> bool {
    matches!(c, 0x09..=0x0d | 0x20)
}

fn is_alphabetic(c: i32) -> bool {
    matches!(c, 0x41..=0x5a | 0x61..=0x7a)
}

/// White space for the grammar's own lexer.
fn is_wide_space(c: i32) -> bool {
    is_space(c)
        || matches!(
            c,
            0x85 | 0xa0 | 0x1680 | 0x2000..=0x200a | 0x2028 | 0x2029 | 0x202f | 0x205f | 0x3000
        )
}

/// Whether a name can have the character. Outside of ASCII this takes too many, but only the end of a
/// keyword depends on it.
fn is_name(c: i32) -> bool {
    match c {
        0x80.. => !is_wide_space(c),
        _ => is_alphabetic(c) || matches!(c, 0x30..=0x39 | 0x5f),
    }
}

fn is_line_break(c: i32) -> bool {
    matches!(c, 0x0a | 0x0d)
}

/// The character, if it is ASCII. NUL is also the end of the input.
fn ascii(c: i32) -> Option<u8> {
    u8::try_from(c).ok().filter(u8::is_ascii)
}

fn sees(lexer: &Lexer<'_>, byte: u8) -> bool {
    lexer.lookahead() == i32::from(byte)
}

fn skip_space(lexer: &mut Lexer<'_>) {
    lexer.advance_blanks(true);
    while is_space(lexer.lookahead()) {
        lexer.advance(true);
        lexer.advance_blanks(true);
    }
}

/// Reads a name or a keyword, or nothing.
fn name<'a>(lexer: &mut Lexer<'a>) -> &'a [u8] {
    let start = lexer.position();
    while is_name(lexer.lookahead()) {
        lexer.advance(false);
    }
    lexer.read_from(start)
}

/// Skips `import` as far as it is here, and says whether all of it is.
fn skip_import(lexer: &mut Lexer<'_>) -> bool {
    for byte in *b"import" {
        if !sees(lexer, byte) {
            return false;
        }
        lexer.advance(true);
    }
    !is_name(lexer.lookahead())
}

fn is_visibility(word: &[u8]) -> bool {
    matches!(word, b"public" | b"private" | b"protected" | b"internal")
}

fn is_modifier(word: &[u8]) -> bool {
    is_visibility(word)
        || matches!(
            word,
            b"actual"
                | b"expect"
                | b"final"
                | b"open"
                | b"abstract"
                | b"sealed"
                | b"const"
                | b"override"
                | b"lateinit"
                | b"tailrec"
                | b"operator"
                | b"infix"
                | b"inline"
                | b"external"
                | b"suspend"
                | b"data"
                | b"inner"
                | b"value"
                | b"annotation"
                | b"noinline"
                | b"crossinline"
                | b"vararg"
        )
}

fn semicolon(lexer: &mut Lexer<'_>) -> u16 {
    lexer.advance(false);
    lexer.mark_end();
    AUTOMATIC_SEMICOLON
}

/// `?` in `String?::plus`, which the grammar's own lexer would read as `?:` and `:`.
fn callable_reference_quest(lexer: &mut Lexer<'_>) -> Option<u16> {
    lexer.advance(false);
    lexer.mark_end();
    while matches!(ascii(lexer.lookahead()), Some(b' ' | b'\t')) {
        lexer.advance(true);
    }
    if !sees(lexer, b'?') {
        for _ in 0..2 {
            if !sees(lexer, b':') {
                return None;
            }
            lexer.advance(false);
        }
    }
    Some(CALLABLE_REFERENCE_QUEST)
}

/// The dot in the name of an import. Before a line break and another `import`, the header ends in front
/// of the dot.
fn import_dot(lexer: &mut Lexer<'_>) -> u16 {
    lexer.mark_end();
    lexer.advance(false);
    let mut newline = false;
    while is_space(lexer.lookahead()) {
        newline |= is_line_break(lexer.lookahead());
        lexer.advance(true);
    }
    if newline && skip_import(lexer) {
        return AUTOMATIC_SEMICOLON;
    }
    lexer.mark_end();
    IMPORT_DOT
}

fn quoted_identifier(lexer: &mut Lexer<'_>) -> Option<u16> {
    lexer.advance(false);
    let start = lexer.position();
    while !lexer.eof() && !sees(lexer, b'`') && !is_line_break(lexer.lookahead()) {
        lexer.advance(false);
    }
    if lexer.position() == start || !sees(lexer, b'`') {
        return None;
    }
    lexer.advance(false);
    lexer.mark_end();
    Some(QUOTED_IDENTIFIER)
}

impl Scanner {
    fn token(&mut self, lexer: &mut Lexer<'_>, valid: &Valid<'_>) -> Option<u16> {
        if let Some(length) = self.comment.take() {
            skip_space(lexer);
            let start = lexer.position();
            let found = valid.has(MULTILINE_COMMENT)
                && self.comment_token(lexer)
                && lexer.position() - start == length as usize;
            return found.then_some(MULTILINE_COMMENT);
        }
        if !valid.in_string() {
            for hint in [DELEGATE_START_HINT, DELEGATE_END_HINT] {
                if valid.has(hint) {
                    lexer.mark_end();
                    self.in_delegate = hint == DELEGATE_START_HINT;
                    return Some(hint);
                }
            }
            if valid.has(PRIMARY_CONSTRUCTOR_HINT) {
                return self.primary_constructor_hint(lexer, valid);
            }
        }
        self.constructor_newline = false;
        if valid.has(AUTOMATIC_SEMICOLON) {
            match self.automatic_semicolon(lexer, valid) {
                End::Token(token) => return Some(token),
                // A token from here on would have the text before it as blank space. That is still better
                // than none in code that is broken anyway.
                End::No { read: true } if !valid.in_string() => return None,
                End::No { .. } => {}
            }
        }
        if valid.has(QUOTED_IDENTIFIER) && !valid.in_string() {
            skip_space(lexer);
            if sees(lexer, b'`') {
                return quoted_identifier(lexer);
            }
        }
        if valid.has(CALLABLE_REFERENCE_QUEST) && sees(lexer, b'?') {
            return callable_reference_quest(lexer);
        }
        if valid.has(IMPORT_DOT) && sees(lexer, b'.') {
            return Some(import_dot(lexer));
        }
        if valid.has(PRIMARY_CONSTRUCTOR_KEYWORD) && !valid.in_string() {
            skip_space(lexer);
            if sees(lexer, b'c') {
                let found = name(lexer) == b"constructor";
                return found.then_some(PRIMARY_CONSTRUCTOR_KEYWORD);
            }
        }
        if valid.in_string()
            && let Some(token) = self.string_content(lexer, valid)
        {
            return Some(token);
        }
        skip_space(lexer);
        if !matches!(ascii(lexer.lookahead()), Some(b'"' | b'$' | b'/')) {
            return None;
        }
        if valid.has(STRING_START) && self.string_start(lexer) {
            return Some(STRING_START);
        }
        (valid.has(MULTILINE_COMMENT) && self.comment_token(lexer)).then_some(MULTILINE_COMMENT)
    }

    // ---- Strings

    /// Passes the run of `byte` here, `$` signs or backslashes, and counts them.
    fn run(&mut self, lexer: &mut Lexer<'_>, byte: u8) -> usize {
        if !sees(lexer, byte) {
            return 0;
        }
        let start = lexer.position();
        if let Some((end, _)) = self.known.at(start) {
            lexer.pass_to(end, false);
            return end - start;
        }
        while sees(lexer, byte) {
            lexer.advance(false);
        }
        let end = lexer.position();
        // Short runs are read again as fast as they are found.
        if end - start > 8 {
            self.known.add(start..end, end, true);
        }
        end - start
    }

    fn string_start(&mut self, lexer: &mut Lexer<'_>) -> bool {
        if self.strings.len() >= MAX_STRINGS {
            return false;
        }
        let dollars = self.run(lexer, b'$').clamp(1, MAX_DOLLARS) as u16;
        if !sees(lexer, b'"') {
            return false;
        }
        lexer.advance(false);
        lexer.mark_end();
        let mut triple = false;
        if sees(lexer, b'"') {
            lexer.advance(false);
            triple = sees(lexer, b'"');
            if triple {
                lexer.advance(false);
                lexer.mark_end();
            }
        }
        self.strings.push(OpenString { dollars, triple });
        true
    }

    /// Text up to an interpolation or the end of the string, or one of these.
    fn string_content(&mut self, lexer: &mut Lexer<'_>, valid: &Valid<'_>) -> Option<u16> {
        let &OpenString { dollars, triple } = self.strings.last()?;
        let start = lexer.position();
        let mut has_content = false;
        loop {
            if triple && lexer.eof() {
                self.unclosed = Some(Unclosed {
                    start,
                    end: lexer.position(),
                });
                return None;
            }
            match ascii(lexer.lookahead()) {
                Some(b'$') if has_content => return Some(STRING_CONTENT),
                Some(b'$') => return self.dollars_in_string(lexer, valid, usize::from(dollars)),
                Some(b'"') if triple => return Some(self.quotes_in_triple(lexer, has_content)),
                c if !triple && (matches!(c, Some(b'"' | b'\n' | b'\r')) || lexer.eof()) => {
                    lexer.mark_end();
                    if has_content {
                        return Some(STRING_CONTENT);
                    }
                    // Without a quote the string ends with the line, as in Kotlin's lexer. So a missing
                    // quote does not turn the code of the rest of the file into strings.
                    self.strings.pop();
                    if sees(lexer, b'"') {
                        lexer.advance(false);
                        lexer.mark_end();
                    }
                    return Some(STRING_END);
                }
                Some(b'\\') if !triple => {
                    // Two backslashes are one that is text. A single one takes the next character with it.
                    has_content = true;
                    let pairs = self.run(lexer, b'\\').is_multiple_of(2);
                    if pairs || is_line_break(lexer.lookahead()) || lexer.eof() {
                        continue;
                    }
                }
                _ => {}
            }
            lexer.advance(false);
            has_content = true;
            if let Some(rest) = &self.unclosed
                && triple
                && (rest.start..rest.end).contains(&lexer.position())
            {
                lexer.pass_to(rest.end, false);
                return None;
            }
            lexer.advance_until(false, |byte| {
                matches!(byte, b'$' | b'"' | b'\\' | b'\n' | b'\r')
            });
        }
    }

    /// The start of an interpolation, or `$` signs that are text.
    fn dollars_in_string(
        &mut self,
        lexer: &mut Lexer<'_>,
        valid: &Valid<'_>,
        needed: usize,
    ) -> Option<u16> {
        lexer.advance(false);
        lexer.mark_end();
        let found = 1 + self.run(lexer, b'$');
        let is_word = is_alphabetic(lexer.lookahead()) || sees(lexer, b'_');
        if found < needed || !(is_word || sees(lexer, b'{')) {
            lexer.mark_end();
            return Some(STRING_CONTENT);
        }
        if found > needed {
            // The first is text, and the next scan looks at the others.
            return Some(STRING_CONTENT);
        }
        lexer.mark_end();
        if is_word {
            return valid
                .has(INTERPOLATION_IDENTIFIER_START)
                .then_some(INTERPOLATION_IDENTIFIER_START);
        }
        lexer.advance(false);
        // `${}` is an error in Kotlin.
        if !valid.has(INTERPOLATION_EXPRESSION_START) || sees(lexer, b'}') {
            return None;
        }
        lexer.mark_end();
        Some(INTERPOLATION_EXPRESSION_START)
    }

    /// One or two quotes are content. Three or more end the string, and all of them belong to its end.
    fn quotes_in_triple(&mut self, lexer: &mut Lexer<'_>, has_content: bool) -> u16 {
        lexer.mark_end();
        for _ in 1..3 {
            lexer.advance(false);
            if !sees(lexer, b'"') {
                lexer.mark_end();
                return STRING_CONTENT;
            }
        }
        if has_content {
            // The content ends before the quotes, and the next scan reads them.
            return STRING_CONTENT;
        }
        while sees(lexer, b'"') {
            lexer.advance(false);
        }
        lexer.mark_end();
        self.strings.pop();
        STRING_END
    }

    // ---- The end of a statement

    fn automatic_semicolon(&mut self, lexer: &mut Lexer<'_>, valid: &Valid<'_>) -> End {
        lexer.mark_end();
        let mut same_line = true;
        while same_line {
            if lexer.eof() {
                return End::Token(AUTOMATIC_SEMICOLON);
            }
            if sees(lexer, b';') {
                return self.semicolon(lexer);
            }
            let c = lexer.lookahead();
            if !is_space(c) {
                break;
            }
            lexer.advance(true);
            same_line = !is_line_break(c);
        }
        skip_space(lexer);
        let start = lexer.position();
        let goes_on = if same_line {
            !(sees(lexer, b'i') && skip_import(lexer))
        } else {
            match ascii(lexer.lookahead()) {
                Some(b';') => return self.semicolon(lexer),
                Some(b'/') => match self.comment_after_line_break(lexer, valid) {
                    End::Token(token) => return End::Token(token),
                    End::No { .. } => true,
                },
                Some(b'@' | b'i' | b'p') if valid.has(BACKING_FIELD_HINT) && !valid.in_string() => {
                    self.backing_field_follows(lexer)
                }
                _ => self.goes_on(lexer, valid),
            }
        };
        if goes_on {
            End::No {
                read: lexer.position() != start,
            }
        } else {
            End::Token(AUTOMATIC_SEMICOLON)
        }
    }

    /// Leaves the `;` in `if (a) b; else c` to the grammar, because it does not end the statement. In a
    /// `when`, `else ->` is the next entry.
    fn semicolon(&mut self, lexer: &mut Lexer<'_>) -> End {
        lexer.advance(false);
        lexer.mark_end();
        if !self.pass_blanks(lexer, false) || name(lexer) != b"else" {
            return End::Token(AUTOMATIC_SEMICOLON);
        }
        self.pass_blanks(lexer, false);
        for byte in *b"->" {
            if !sees(lexer, byte) {
                return End::No { read: true };
            }
            lexer.advance(false);
        }
        End::Token(AUTOMATIC_SEMICOLON)
    }

    /// Looks past the comments here. If the statement ends, it ends before them.
    fn comment_after_line_break(&mut self, lexer: &mut Lexer<'_>, valid: &Valid<'_>) -> End {
        let start = lexer.position();
        lexer.advance(false);
        if sees(lexer, b'*') {
            if !self.block_comment(lexer, false) {
                let length = lexer.position() - start;
                let goes_on = if self.pass_blanks(lexer, false) {
                    self.goes_on(lexer, valid)
                } else {
                    !lexer.eof()
                };
                if !goes_on || valid.in_string() {
                    return End::Token(AUTOMATIC_SEMICOLON);
                }
                // The grammar's own lexer cannot read this comment, so the next scan has to.
                self.comment = u32::try_from(length).ok();
                return End::Token(COMMENT_CONTINUATION_HINT);
            }
        } else if sees(lexer, b'/') {
            lexer.reset(start);
        } else {
            // A division.
            return End::No { read: true };
        }
        if !self.pass_blanks(lexer, true) || self.goes_on(lexer, valid) {
            End::No { read: true }
        } else {
            End::Token(AUTOMATIC_SEMICOLON)
        }
    }

    /// Whether the token here continues the statement on the line before.
    fn goes_on(&mut self, lexer: &mut Lexer<'_>, valid: &Valid<'_>) -> bool {
        let c = lexer.lookahead();
        if valid.has(CALL_LAMBDA_HINT) && (is_name(c) || matches!(ascii(c), Some(b'@' | b'`'))) {
            return self.goes_on_after_call(lexer, valid);
        }
        match ascii(c) {
            Some(b'{') => !valid.has(EXPRESSION_END_HINT) || self.in_delegate || valid.in_string(),
            Some(b'a'..=b'z') => {
                let word = name(lexer);
                self.goes_on_with(lexer, valid, word)
            }
            _ => goes_on_with_operator(lexer),
        }
    }

    /// Whether `word`, which the lexer has just passed, continues a statement.
    fn goes_on_with(&mut self, lexer: &mut Lexer<'_>, valid: &Valid<'_>, word: &[u8]) -> bool {
        match word {
            b"as" => true,
            b"by" => valid.has(BY_DELEGATION_HINT),
            b"catch" | b"finally" => valid.has(TRY_CLAUSE_HINT),
            b"field" => valid.has(BACKING_FIELD_HINT),
            // `else ->` is a branch of a `when`.
            b"else" => {
                if !self.pass_blanks(lexer, true) || !sees(lexer, b'-') {
                    return true;
                }
                lexer.advance(true);
                !sees(lexer, b'>')
            }
            b"where" => self.type_constraint_follows(lexer),
            _ => false,
        }
    }

    /// After a call, a lambda with annotations or a label can follow on the next line.
    fn goes_on_after_call(&mut self, lexer: &mut Lexer<'_>, valid: &Valid<'_>) -> bool {
        let has_annotations = sees(lexer, b'@');
        if !self.annotations(lexer) {
            return false;
        }
        if sees(lexer, b'{') {
            return true;
        }
        let mut word = name(lexer);
        if word.is_empty() {
            if !sees(lexer, b'`') || !self.pass_quoted(lexer) {
                return false;
            }
        } else if has_annotations {
            word = &[];
        }
        if self.pass_blanks(lexer, false) && sees(lexer, b'@') {
            lexer.advance(false);
            if self.pass_blanks(lexer, false) && sees(lexer, b'{') {
                return true;
            }
        }
        self.goes_on_with(lexer, valid, word)
    }

    /// `T : Any` after a `where`. Otherwise `where` is a name, as in `where(x)`.
    fn type_constraint_follows(&mut self, lexer: &mut Lexer<'_>) -> bool {
        if !self.pass_blanks(lexer, false) || !self.annotations(lexer) {
            return false;
        }
        if name(lexer).is_empty() && !(sees(lexer, b'`') && self.pass_quoted(lexer)) {
            return false;
        }
        if !self.pass_blanks(lexer, false) || !sees(lexer, b':') {
            return false;
        }
        lexer.advance(false);
        !sees(lexer, b':')
    }

    /// `field` after annotations and a visibility.
    fn backing_field_follows(&mut self, lexer: &mut Lexer<'_>) -> bool {
        if !self.annotations(lexer) {
            return false;
        }
        let mut word = name(lexer);
        if is_visibility(word) && self.pass_blanks(lexer, false) {
            word = name(lexer);
        }
        word == b"field"
    }

    // ---- The header of a class

    /// Whether `constructor` follows after annotations and modifiers. If not, the header can end here.
    fn primary_constructor_hint(
        &mut self,
        lexer: &mut Lexer<'_>,
        valid: &Valid<'_>,
    ) -> Option<u16> {
        let mut newline = std::mem::take(&mut self.constructor_newline);
        while is_wide_space(lexer.lookahead()) {
            newline |= is_line_break(lexer.lookahead());
            lexer.advance(true);
        }
        let start = lexer.position();
        if sees(lexer, b'/') {
            if !valid.has(MULTILINE_COMMENT) || !self.comment_token(lexer) {
                return None;
            }
            let has_line_break = |byte: &u8| is_line_break(i32::from(*byte));
            self.constructor_newline = newline || lexer.read_from(start).iter().any(has_line_break);
            return Some(MULTILINE_COMMENT);
        }
        let end = valid
            .has(AUTOMATIC_SEMICOLON)
            .then_some(AUTOMATIC_SEMICOLON);
        if sees(lexer, b';') {
            semicolon(lexer);
            return end;
        }
        lexer.mark_end();
        if lexer.eof() {
            return end;
        }
        let first = ascii(lexer.lookahead());
        let mut first_word: Option<&[u8]> = None;
        loop {
            if !self.annotations(lexer) {
                break;
            }
            let word = name(lexer);
            first_word.get_or_insert(word);
            if word == b"constructor" && self.pass_blanks(lexer, false) && sees(lexer, b'(') {
                return Some(PRIMARY_CONSTRUCTOR_HINT);
            }
            if !is_modifier(word) || !self.pass_blanks(lexer, false) {
                break;
            }
        }
        let goes_on = match (first_word.unwrap_or_default(), first) {
            (b"import", _) if !newline => false,
            _ if !newline => true,
            (_, Some(b'(' | b'{')) => true,
            (b"", Some(b'@')) => false,
            (b"", _) => goes_on_with_operator(lexer),
            (word, _) => self.goes_on_with(lexer, valid, word),
        };
        end.filter(|_| !goes_on)
    }

    // ---- Comments

    fn comment_token(&mut self, lexer: &mut Lexer<'_>) -> bool {
        if !sees(lexer, b'/') {
            return false;
        }
        lexer.advance(false);
        if !sees(lexer, b'*') {
            return false;
        }
        self.block_comment(lexer, false);
        lexer.mark_end();
        true
    }

    /// Reads a block comment from its first `*` on. False if the grammar's own lexer cannot read it.
    ///
    /// A comment that has no end goes on to the end of the file for Kotlin. Here it ends at the first `*/`
    /// or with the line, so that the code after it stays code.
    fn block_comment(&mut self, lexer: &mut Lexer<'_>, skip: bool) -> bool {
        let start = lexer.position();
        if !self.unclosed_comments.starts.contains(&start) {
            lexer.advance(skip);
            // The comments inside of it, and whether there was one or a NUL.
            let mut open = Vec::new();
            let mut is_plain = true;
            loop {
                lexer.advance_until(skip, |byte| matches!(byte, b'/' | b'*' | 0));
                if lexer.eof() {
                    break;
                }
                let c = ascii(lexer.lookahead());
                lexer.advance(skip);
                match c {
                    Some(b'/') if sees(lexer, b'*') => {
                        open.push(lexer.position());
                        lexer.advance(skip);
                        is_plain = false;
                    }
                    Some(b'*') if sees(lexer, b'/') => {
                        lexer.advance(skip);
                        let last = &mut self.unclosed_comments.last_end;
                        *last = lexer.position().max(*last);
                        if open.pop().is_none() {
                            return is_plain;
                        }
                    }
                    Some(0) => is_plain = false,
                    _ => {}
                }
            }
            self.unclosed_comments.starts.insert(start);
            self.unclosed_comments.starts.extend(open);
            lexer.reset(start);
        }
        lexer.advance(skip);
        let has_end = self.unclosed_comments.last_end > lexer.position();
        while !lexer.eof() && (has_end || !is_line_break(lexer.lookahead())) {
            let ends = sees(lexer, b'*');
            lexer.advance(skip);
            if ends && sees(lexer, b'/') {
                lexer.advance(skip);
                break;
            }
        }
        false
    }

    // ---- Looking ahead

    /// Passes white space and comments. False after a `/` that starts no comment.
    fn pass_blanks(&mut self, lexer: &mut Lexer<'_>, skip: bool) -> bool {
        let mut comments = Vec::new();
        let complete = loop {
            while is_wide_space(lexer.lookahead()) {
                lexer.advance(skip);
            }
            if !sees(lexer, b'/') {
                break true;
            }
            let start = lexer.position();
            if let Some((end, complete)) = self.known.at(start) {
                lexer.pass_to(end, skip);
                break complete;
            }
            lexer.advance(skip);
            if sees(lexer, b'/') {
                // NUL ends such a comment for the grammar's own lexer.
                lexer.advance_until(skip, |byte| matches!(byte, b'\n' | b'\r' | 0));
            } else if sees(lexer, b'*') {
                self.block_comment(lexer, skip);
            } else {
                break false;
            }
            comments.push(start);
        };
        if !comments.is_empty() {
            self.known.add(comments, lexer.position(), complete);
        }
        complete
    }

    /// Passes the annotations here and the blanks after them. True if there are none.
    fn annotations(&mut self, lexer: &mut Lexer<'_>) -> bool {
        let mut starts = Vec::new();
        let mut complete = true;
        while complete && sees(lexer, b'@') {
            let start = lexer.position();
            if let Some((end, is_complete)) = self.known.at(start) {
                lexer.pass_to(end, false);
                complete = is_complete;
                break;
            }
            starts.push(start);
            complete = self.annotation(lexer) && self.pass_blanks(lexer, false);
        }
        if !starts.is_empty() {
            self.known.add(starts, lexer.position(), complete);
        }
        complete
    }

    /// `@Name`, `@a.b.Name<T>(..)`, `@get:Name` or `@[A B]`.
    fn annotation(&mut self, lexer: &mut Lexer<'_>) -> bool {
        lexer.advance(false);
        loop {
            if !self.pass_blanks(lexer, false) {
                return false;
            }
            if sees(lexer, b'[') {
                return self.pass_brackets(lexer);
            }
            if name(lexer).is_empty() && !(sees(lexer, b'`') && self.pass_quoted(lexer)) {
                return false;
            }
            if !self.pass_blanks(lexer, false) {
                return false;
            }
            if !sees(lexer, b':') && !sees(lexer, b'.') {
                break;
            }
            lexer.advance(false);
        }
        if sees(lexer, b'<') && !self.pass_brackets(lexer) || !self.pass_blanks(lexer, false) {
            return false;
        }
        !sees(lexer, b'(') || self.pass_brackets(lexer)
    }

    /// Passes a name in backticks.
    fn pass_quoted(&mut self, lexer: &mut Lexer<'_>) -> bool {
        lexer.advance(false);
        while !lexer.eof() && !sees(lexer, b'`') && !is_line_break(lexer.lookahead()) {
            lexer.advance(false);
        }
        let closed = sees(lexer, b'`');
        lexer.advance(false);
        closed
    }

    /// Passes the bracket here and all up to the one that closes it, with strings and comments. This
    /// uses no recursion, because the brackets can nest deeply.
    fn pass_brackets(&mut self, lexer: &mut Lexer<'_>) -> bool {
        enum Open {
            Bracket {
                start: usize,
                end: u8,
            },
            Quote {
                quote: u8,
                triple: bool,
                dollars: usize,
            },
        }
        let mut open = Vec::new();
        let complete = loop {
            if lexer.eof() {
                break open.is_empty();
            }
            let c = ascii(lexer.lookahead());
            match open.last() {
                Some(&Open::Quote {
                    quote,
                    triple,
                    dollars,
                }) => {
                    if c == Some(quote) {
                        lexer.advance(false);
                        let mut closed = !triple;
                        if triple && sees(lexer, quote) {
                            lexer.advance(false);
                            closed = sees(lexer, quote);
                            if closed {
                                lexer.advance(false);
                            }
                        }
                        if closed {
                            open.pop();
                        }
                    } else if c == Some(b'$') && quote == b'"' {
                        let found = self.run(lexer, b'$');
                        if found >= dollars && sees(lexer, b'{') {
                            let start = lexer.position();
                            open.push(Open::Bracket { start, end: b'}' });
                            lexer.advance(false);
                        }
                    } else {
                        if c == Some(b'\\') && !triple && quote != b'`' {
                            lexer.advance(false);
                        }
                        if !triple && is_line_break(lexer.lookahead()) {
                            open.pop();
                        } else {
                            lexer.advance(false);
                        }
                    }
                    continue;
                }
                Some(&Open::Bracket { start, end }) if c == Some(end) => {
                    lexer.advance(false);
                    open.pop();
                    self.known.add([start], lexer.position(), true);
                    if open.is_empty() {
                        break true;
                    }
                    continue;
                }
                Some(_) | None => {}
            }
            let in_types = matches!(open.last(), None | Some(Open::Bracket { end: b'>', .. }));
            let end = match c {
                Some(b'(') => b')',
                Some(b'[') => b']',
                Some(b'{') => b'}',
                Some(b'<') if in_types => b'>',
                Some(b'/') => {
                    self.pass_blanks(lexer, false);
                    continue;
                }
                _ => {
                    let dollars = self.run(lexer, b'$').max(1);
                    let quote = ascii(lexer.lookahead());
                    lexer.advance(false);
                    let Some(quote @ (b'"' | b'\'' | b'`')) = quote else {
                        continue;
                    };
                    let mut triple = false;
                    if quote == b'"' && sees(lexer, quote) {
                        lexer.advance(false);
                        if !sees(lexer, quote) {
                            // An empty string.
                            continue;
                        }
                        lexer.advance(false);
                        triple = true;
                    }
                    open.push(Open::Quote {
                        quote,
                        triple,
                        dollars,
                    });
                    continue;
                }
            };
            let start = lexer.position();
            match self.known.at(start) {
                Some((end, true)) => lexer.pass_to(end, false),
                Some((end, false)) => {
                    lexer.pass_to(end, false);
                    break false;
                }
                None => {
                    lexer.advance(false);
                    open.push(Open::Bracket { start, end });
                    continue;
                }
            }
            if open.is_empty() {
                break true;
            }
        };
        let unclosed = open.iter().filter_map(|open| match open {
            Open::Bracket { start, .. } => Some(*start),
            Open::Quote { .. } => None,
        });
        if !complete {
            self.known.add(unclosed, lexer.position(), false);
        }
        complete
    }
}

/// Whether the character here is an operator or a bracket that continues the statement before a line
/// break. `(`, `[`, `+` and `-` start a new one, and so does `::`. `->` belongs to the parameters of a
/// lambda or to the conditions in a `when`.
fn goes_on_with_operator(lexer: &mut Lexer<'_>) -> bool {
    match ascii(lexer.lookahead()) {
        Some(b',' | b'.' | b'*' | b'%' | b'>' | b'<' | b'=' | b'?' | b'|' | b'&') => true,
        Some(b':') => {
            lexer.advance(true);
            !sees(lexer, b':')
        }
        Some(b'!') => {
            lexer.advance(true);
            sees(lexer, b'=')
        }
        Some(b'-') => {
            lexer.advance(true);
            sees(lexer, b'>')
        }
        _ => false,
    }
}
