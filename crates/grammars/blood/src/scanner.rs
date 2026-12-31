//! The external scanner of the Blood grammar, translated from the `scanner.c` named in `UPSTREAM`.
//!
//! Resolves expression continuations, string boundaries and newline-separated type arguments.
//! The rules follow `compiler/syntax/parse/` in the Blood compiler, and the paths below are in there.
//!
//! `update.sh` does not regenerate this file. When the C scanner changes, carry the change over here.
//!
//! Changed for Frigg: `PATH_DOT`, `OPEN_DOT`, `RECORD_LBRACE`, `OPEN_LBRACE`, `LINE_MINUS` to `BREAK_EOL`,
//! and `HEADER_LBRACE` are not in the C scanner.

use frigg_syntax_tables::{ExternalScanner, Lexer};

/// Text of a `"..."` string up to `"`, `\` or `$`. It is external so that a `//` inside a string does
/// not start a comment.
const STRING_CONTENT: u16 = 0;
/// `r"..."`, `r#"..."#` and so on, without escapes or interpolation.
const RAW_STRING: u16 = 1;
/// `[` on the line of the expression before it. At the start of a line it opens a list.
const NO_NL_LBRACKET: u16 = 2;
/// `(` on the line of the expression before it. At the start of a line it opens a tuple.
const NO_NL_LPAREN: u16 = 3;
/// `{` on the line of the expression before it, if a closure header such as `x =>` or `(x) -> R =>`
/// may follow (`block_find_header_end` in `closure.blood`).
const NO_NL_CLOSURE_LBRACE: u16 = 4;
/// `.` that continues an expression (`expr_dot_literal_ahead` in `expr.blood`). After a line break
/// `.Some` and `.{` start a new one. `..`, `..=` and `...` are never split.
const MEMBER_DOT: u16 = 5;
/// `.` between path components.
const PATH_DOT: u16 = 6;
/// `.` ambiguous between member access and a path.
const OPEN_DOT: u16 = 7;
/// `{` before the fields of a `construct_expr`, on the line of what they belong to.
const RECORD_LBRACE: u16 = 8;
/// `{` where the scanner cannot tell fields from a block.
const OPEN_LBRACE: u16 = 9;
/// `view` at the end of a line, where it is a plain name and does not open `view T`.
const VIEW_EOL: u16 = 10;
/// The empty end of an applied expression after its `>` (`type_scan_close_step` in
/// `expr/type_args.blood`).
const APPLIED_END: u16 = 11;
/// Empty, between the `>` of an applied expression and a `{` on the same line.
const APPLIED_LBRACE: u16 = 12;
/// The empty separator of type arguments on two lines (`parse_expr_type_args` in `closure.blood`).
const TYPE_ARG_NL: u16 = 13;
/// `-` at the start of a line and right before its operand, which starts a new expression
/// (`expr_line_prefix` in `expr.blood`).
const LINE_MINUS: u16 = 14;
/// `assert` before a token that cannot start its operand, where it is a plain name
/// (`assert_takes_operand` in `expr.blood`).
const ASSERT_NAME: u16 = 15;
/// `return` at the end of a line, where it has no value (`control_value` in `control.blood`).
const RETURN_EOL: u16 = 16;
/// `break` without a value at the end of a line.
const BREAK_EOL: u16 = 17;

// These are never emitted. The grammar allows them where the scanner has to hold a token back.

/// After a keyword such as `assert` or `try`, where `(` and `[` start the operand.
const NO_POSTFIX_OPEN: u16 = 18;
/// After a keyword such as `fail` or `try`, where `{` opens a block.
const NO_POSTFIX_BRACE: u16 = 19;
/// After `assert` and `fail`, where `.Variant` after a space starts the operand.
const NO_DETACHED_DOT: u16 = 20;
/// After `try` and `let assert`, where `.Variant` always starts the operand.
const NO_MEMBER_DOT: u16 = 21;
/// A header such as `if cond` can end here, so `{}` can be its body.
const HEADER_LBRACE: u16 = 22;
/// Valid only while the parser recovers from an error, when it allows every token.
const ERROR_SENTINEL: u16 = 23;

const MAX_NEST_DEPTH: usize = 64;
/// Bound lookahead for unterminated closure headers and type arguments.
const MAX_LOOKAHEAD: usize = 4096;

/// Limit the suffix scanned at each dot to avoid quadratic work on long paths.
const MAX_NAMES_AHEAD: usize = 256;

/// Words that can be alone in a block and are no fields.
const NOT_FIELDS: [&str; 6] = ["return", "break", "continue", "true", "false", "self"];

struct Scanner;

pub(crate) fn create() -> Box<dyn ExternalScanner> {
    Box::new(Scanner)
}

impl ExternalScanner for Scanner {
    fn scan(&mut self, lexer: &mut Lexer<'_>, valid_symbols: &[bool]) -> bool {
        match scan(lexer, valid_symbols) {
            Some(token) => {
                lexer.set_result_symbol(token);
                true
            }
            None => false,
        }
    }

    fn serialize(&mut self, _buffer: &mut [u8]) -> usize {
        0
    }

    fn deserialize(&mut self, _buffer: &[u8]) {}
}

fn is(c: i32, byte: u8) -> bool {
    c == i32::from(byte)
}

fn is_newline(c: i32) -> bool {
    is(c, b'\n') || is(c, b'\r')
}

fn is_hspace(c: i32) -> bool {
    matches!(c, 0x20 | 0x09 | 0x0b | 0x0c | 0xfeff | 0x2060 | 0x200b)
}

/// The character, if it is ASCII, and NUL otherwise.
fn ascii(c: i32) -> u8 {
    u8::try_from(c).ok().filter(u8::is_ascii).unwrap_or(0)
}

fn is_ident_start(c: i32) -> bool {
    matches!(ascii(c), b'A'..=b'Z' | b'a'..=b'z' | b'_')
}

fn is_ident_continue(c: i32) -> bool {
    is_ident_start(c) || ascii(c).is_ascii_digit()
}

/// The start of `.Variant` or `.{`, which is a value of its own.
fn starts_dot_literal(c: i32) -> bool {
    matches!(ascii(c), b'A'..=b'Z' | b'{')
}

fn scan(lexer: &mut Lexer<'_>, valid_symbols: &[bool]) -> Option<u16> {
    let valid = |token: u16| valid_symbols[usize::from(token)];
    if valid(ERROR_SENTINEL) {
        return None;
    }
    if valid(STRING_CONTENT) {
        return string_content(lexer);
    }
    if !(RAW_STRING..=BREAK_EOL).any(valid) {
        return None;
    }
    if valid(APPLIED_END) || valid(APPLIED_LBRACE) || valid(TYPE_ARG_NL) {
        lexer.mark_end();
    }

    let mut saw_newline = false;
    let mut saw_hspace = false;
    let mut c = lexer.lookahead();
    loop {
        if is_newline(c) {
            saw_newline = true;
        } else if is_hspace(c) {
            saw_hspace = true;
        } else {
            break;
        }
        lexer.advance(true);
        let blanks = lexer.advance_blanks(true);
        saw_newline |= blanks.contains(&b'\n');
        saw_hspace |= blanks.contains(&b' ');
        c = lexer.lookahead();
    }
    if c == 0 && lexer.eof() {
        return valid(APPLIED_END).then_some(APPLIED_END);
    }

    if valid(APPLIED_END) {
        match ascii(c) {
            b'/' => {
                lexer.advance(false);
                let comment = is(lexer.lookahead(), b'/');
                return (!comment && saw_newline).then_some(APPLIED_END);
            }
            b')' | b']' | b'}' | b',' | b';' => return Some(APPLIED_END),
            b'.' if saw_newline => {
                let can_continue = valid(MEMBER_DOT) && !valid(NO_MEMBER_DOT);
                return dot_after_applied(lexer, can_continue);
            }
            _ if saw_newline => return Some(APPLIED_END),
            _ => {}
        }
    }

    if valid(APPLIED_LBRACE) && !saw_newline && is(c, b'{') {
        return Some(APPLIED_LBRACE);
    }

    if valid(TYPE_ARG_NL) && saw_newline {
        if is(c, b'f') {
            return (!continues_type(&mut Ahead::new(lexer, MAX_LOOKAHEAD))).then_some(TYPE_ARG_NL);
        }
        if is_ident_continue(c) || matches!(ascii(c), b'(' | b'[' | b'|' | b'$') {
            return Some(TYPE_ARG_NL);
        }
    }

    match ascii(c) {
        b'v' if valid(VIEW_EOL) => at_line_end(lexer, "view").then_some(VIEW_EOL),
        b'b' if valid(BREAK_EOL) => at_line_end(lexer, "break").then_some(BREAK_EOL),
        b'a' if valid(ASSERT_NAME) => assert_name(lexer).then_some(ASSERT_NAME),
        b'-' if valid(LINE_MINUS) && saw_newline => {
            lexer.advance(false);
            lexer.mark_end();
            let next = lexer.lookahead();
            let ends = is_hspace(next)
                || is_newline(next)
                || matches!(ascii(next), b'=' | b'>' | b'/' | 0);
            (!ends).then_some(LINE_MINUS)
        }
        b'r' if valid(RAW_STRING) || valid(RETURN_EOL) => {
            lexer.advance(false);
            if is(lexer.lookahead(), b'e') {
                let ends = valid(RETURN_EOL) && at_line_end(lexer, "eturn");
                return ends.then_some(RETURN_EOL);
            }
            if !valid(RAW_STRING) || !Ahead::new(lexer, usize::MAX).raw_string_after_r()? {
                return None;
            }
            lexer.mark_end();
            Some(RAW_STRING)
        }
        b'[' if valid(NO_NL_LBRACKET) && !valid(NO_POSTFIX_OPEN) && !saw_newline => {
            lexer.advance(false);
            lexer.mark_end();
            Some(NO_NL_LBRACKET)
        }
        b'(' if valid(NO_NL_LPAREN) && !valid(NO_POSTFIX_OPEN) && !saw_newline => {
            lexer.advance(false);
            lexer.mark_end();
            Some(NO_NL_LPAREN)
        }
        b'{' if (valid(NO_NL_CLOSURE_LBRACE) || valid(RECORD_LBRACE))
            && !valid(NO_POSTFIX_BRACE)
            && !saw_newline =>
        {
            lexer.advance(false);
            lexer.mark_end();
            let start = lexer.position();
            let mut ahead = Ahead::new(lexer, MAX_LOOKAHEAD);
            let is_closure = closure_header(&mut ahead).is_some();
            // It stopped before the `>` of a `=>`, maybe of one inside a type.
            let may_be_closure = ahead.sees(b'>') || ahead.budget == 0;
            if is_closure && valid(NO_NL_CLOSURE_LBRACE) {
                return Some(NO_NL_CLOSURE_LBRACE);
            }
            if !valid(RECORD_LBRACE) {
                return None;
            }
            lexer.reset(start);
            match opens_fields(&mut Ahead::new(lexer, MAX_LOOKAHEAD), valid(HEADER_LBRACE)) {
                Some(true) if !may_be_closure => Some(RECORD_LBRACE),
                Some(false) => None,
                _ => Some(OPEN_LBRACE),
            }
        }
        b'.' if (MEMBER_DOT..=OPEN_DOT).any(valid)
            && !valid(NO_MEMBER_DOT)
            && (!valid(NO_DETACHED_DOT) || saw_newline || !saw_hspace) =>
        {
            lexer.advance(false);
            lexer.mark_end();
            if is(lexer.lookahead(), b'.') {
                return None;
            }
            if saw_newline && starts_dot_literal(Ahead::new(lexer, usize::MAX).next_token().0) {
                return None;
            }
            Some(match (valid(PATH_DOT), valid(MEMBER_DOT)) {
                (false, _) => MEMBER_DOT,
                (true, false) => PATH_DOT,
                (true, true) => match names_a_path(&mut Ahead::new(lexer, MAX_NAMES_AHEAD)) {
                    Some(true) => PATH_DOT,
                    Some(false) => MEMBER_DOT,
                    None => OPEN_DOT,
                },
            })
        }
        _ => None,
    }
}

fn string_content(lexer: &mut Lexer<'_>) -> Option<u16> {
    let ends = |lexer: &Lexer<'_>| match lexer.lookahead() {
        0 => lexer.eof(),
        c => matches!(ascii(c), b'"' | b'\\' | b'$'),
    };
    if ends(lexer) {
        return None;
    }
    while !ends(lexer) {
        lexer.advance(false);
    }
    lexer.mark_end();
    Some(STRING_CONTENT)
}

/// A `.` at the start of the line after an applied expression.
fn dot_after_applied(lexer: &mut Lexer<'_>, can_continue: bool) -> Option<u16> {
    lexer.advance(false);
    let next = lexer.lookahead();
    if is(next, b'.') || !can_continue || starts_dot_literal(next) {
        return Some(APPLIED_END);
    }
    lexer.mark_end();
    if (is_hspace(next) || is_newline(next) || is(next, b'/'))
        && starts_dot_literal(Ahead::new(lexer, usize::MAX).next_token().0)
    {
        return None;
    }
    Some(MEMBER_DOT)
}

/// Classify a dotted name by its following token. `None` leaves ambiguous cases such as
/// a following `<` or string to the grammar.
fn names_a_path(ahead: &mut Ahead<'_, '_>) -> Option<bool> {
    loop {
        if ascii(ahead.next_token().0).is_ascii_digit() {
            return Some(false);
        }
        ahead.ident()?;
        let (next, after_newline) = ahead.next_token();
        match ascii(next) {
            b'.' => {
                ahead.advance()?;
                if ahead.sees(b'.') || (after_newline && starts_dot_literal(ahead.next_token().0)) {
                    return Some(true);
                }
            }
            b'(' | b'[' => return Some(after_newline),
            b'{' => return Some(false),
            b'<' if !after_newline => {
                ahead.advance()?;
                return (ahead.sees(b'=') || ahead.sees(b'<')).then_some(true);
            }
            b'?' if !after_newline => {
                ahead.advance()?;
                return ahead.sees(b'?').then_some(true);
            }
            b'}' | b')' | b']' | b',' | b';' | b'=' | b'!' | b'%' | b'&' | b'*' | b'+' | b'-'
            | b'/' | b'>' | b'^' | b'|' | b'@' => return Some(true),
            _ if is_ident_start(next) => return Some(true),
            _ => return None,
        }
    }
}

/// Whether the text after a `{` can only be the fields of a record, or only a block (`brace_field_shape`
/// in `control.blood`). `None` where both occur, as in `{ a }`.
fn opens_fields(ahead: &mut Ahead<'_, '_>, header: bool) -> Option<bool> {
    ahead.trivia()?;
    let empty = ahead.sees(b'}');
    loop {
        match ascii(ahead.peek()) {
            b'}' => {
                ahead.advance()?;
                // `assert T {}.x` is one expression, not `assert T`, `{}` and `.x`.
                if empty && !header && ahead.sees(b'.') {
                    ahead.advance()?;
                    return is_ident_start(ahead.peek()).then_some(true);
                }
                return ended_fields(ahead);
            }
            b'.' => {
                ahead.advance()?;
                if !ahead.sees(b'.') {
                    return Some(false);
                }
                ahead.advance()?;
                // A template can have `..$items` in both.
                return (!ahead.sees(b'$') && !ahead.sees(b'=')).then_some(true);
            }
            _ if !is_ident_start(ahead.peek()) => return Some(false),
            _ => {}
        }
        let word = ahead.ident()?;
        if NOT_FIELDS.iter().any(|reserved| word.is(reserved)) {
            return Some(false);
        }
        let saw_newline = ahead.trivia()?;
        match ascii(ahead.peek()) {
            b',' => return Some(true),
            b':' => {
                ahead.advance()?;
                return Some(!ahead.sees(b':'));
            }
            b'}' | b'.' => {}
            // Fields without a comma are on lines of their own.
            _ if !saw_newline => return Some(false),
            _ => {}
        }
    }
}

/// The same for a `{ a }` or `{}` that was read, from the token after it.
fn ended_fields(ahead: &mut Ahead<'_, '_>) -> Option<bool> {
    let (next, after_newline) = ahead.next_token();
    let operator = ascii(next);
    match operator {
        b'{' if !after_newline => Some(true),
        // `Some { a } = value`, `Some { a } => value` and `Some { a } == value`.
        b'=' => Some(true),
        b'&' | b'|' => {
            ahead.advance()?;
            ahead.sees(operator).then_some(true)
        }
        b'!' => {
            ahead.advance()?;
            ahead.sees(b'=').then_some(true)
        }
        b'e' | b'i' => {
            let word = ahead.ident()?;
            if word.is("else") {
                return Some(false);
            }
            word.is("is").then_some(true)
        }
        _ => None,
    }
}

/// Whether the word at an `f` is `from {`, `fails {` or `fails E` on one line, which belongs to the
/// type before it.
fn continues_type(ahead: &mut Ahead<'_, '_>) -> bool {
    let Some(word) = ahead.ident() else {
        return false;
    };
    if word.is("from") {
        return is(ahead.next_token().0, b'{');
    }
    if word.is("fails") {
        let (next, after_newline) = ahead.next_token();
        return is(next, b'{') || (!after_newline && is_ident_start(next));
    }
    false
}

/// Reads `word`, and nothing behind it when it does not end there.
fn word(lexer: &mut Lexer<'_>, word: &str) -> bool {
    for letter in word.bytes() {
        if !is(lexer.lookahead(), letter) {
            return false;
        }
        lexer.advance(false);
    }
    if is_ident_continue(lexer.lookahead()) {
        return false;
    }
    lexer.mark_end();
    true
}

/// Whether `assert` is a name here: a `{` or `|` behind it is the body or the operator of something else.
fn assert_name(lexer: &mut Lexer<'_>) -> bool {
    word(lexer, "assert")
        && matches!(
            ascii(Ahead::new(lexer, MAX_LOOKAHEAD).next_token().0),
            b'{' | b'|'
        )
}

fn at_line_end(lexer: &mut Lexer<'_>, text: &str) -> bool {
    if !word(lexer, text) {
        return false;
    }
    while is_hspace(lexer.lookahead()) {
        lexer.advance(false);
    }
    let mut at_line_end = is_newline(lexer.lookahead());
    if is(lexer.lookahead(), b'/') {
        lexer.advance(false);
        at_line_end = is(lexer.lookahead(), b'/');
    }
    at_line_end
}

/// Bounded lookahead. `None` indicates a mismatch, end of input or exhausted budget.
struct Ahead<'l, 's> {
    lexer: &'l mut Lexer<'s>,
    budget: usize,
}

impl<'l, 's> Ahead<'l, 's> {
    fn new(lexer: &'l mut Lexer<'s>, budget: usize) -> Self {
        Self { lexer, budget }
    }

    /// The next character, or 0 at the end of the input.
    fn peek(&self) -> i32 {
        self.lexer.lookahead()
    }

    fn sees(&self, byte: u8) -> bool {
        is(self.peek(), byte)
    }

    fn at_end(&self) -> bool {
        self.peek() == 0 && self.lexer.eof()
    }

    fn advance(&mut self) -> Option<()> {
        self.budget = self.budget.checked_sub(1)?;
        self.lexer.advance(false);
        Some(())
    }

    fn expect(&mut self, byte: u8) -> Option<()> {
        if self.sees(byte) {
            self.advance()
        } else {
            None
        }
    }

    /// The rest of a line comment.
    fn line(&mut self) -> Option<()> {
        while !self.at_end() && !is_newline(self.peek()) {
            self.advance()?;
        }
        Some(())
    }

    /// The first character after blank space and line comments, and whether a newline came before it.
    /// The character is 0 at the end, and `/` when a single `/` was read.
    fn next_token(&mut self) -> (i32, bool) {
        let mut saw_newline = false;
        let c = self.skip_blank(&mut saw_newline).unwrap_or(0);
        (c, saw_newline)
    }

    fn skip_blank(&mut self, saw_newline: &mut bool) -> Option<i32> {
        loop {
            let c = self.peek();
            if is_newline(c) || is_hspace(c) {
                *saw_newline |= is_newline(c);
                self.advance()?;
                let blanks = self.lexer.advance_blanks(false);
                *saw_newline |= blanks.contains(&b'\n');
                let left = self.budget.checked_sub(blanks.len());
                self.budget = left.unwrap_or(0);
                left?;
            } else if is(c, b'/') {
                self.advance()?;
                if !self.sees(b'/') {
                    return Some(c);
                }
                self.line()?;
            } else {
                return Some(c);
            }
        }
    }

    /// Goes to the next token, and fails at the end and at a single `/`.
    fn trivia(&mut self) -> Option<bool> {
        let (c, saw_newline) = self.next_token();
        (c != 0 && !is(c, b'/')).then_some(saw_newline)
    }

    /// The rest of a raw string after its `r`: `false` when it is none, such as `r#fn` or `row`.
    fn raw_string_after_r(&mut self) -> Option<bool> {
        let mut hashes = 0u32;
        while self.sees(b'#') {
            hashes = hashes.checked_add(1)?;
            self.advance()?;
        }
        if !self.sees(b'"') {
            return Some(false);
        }
        self.advance()?;
        while !self.at_end() {
            let quote = self.sees(b'"');
            self.advance()?;
            if !quote {
                continue;
            }
            let mut closing = 0;
            while closing < hashes && self.sees(b'#') {
                closing += 1;
                self.advance()?;
            }
            if closing == hashes {
                return Some(true);
            }
        }
        None
    }

    /// A name, or a raw one such as `r#fn`.
    fn ident(&mut self) -> Option<Ident> {
        let mut ident = Ident::default();
        if !is_ident_start(self.peek()) {
            return None;
        }
        if self.sees(b'r') {
            self.advance()?;
            if self.sees(b'#') {
                self.advance()?;
                if !is_ident_start(self.peek()) {
                    return None;
                }
                ident.raw = true;
            } else {
                ident.push(b'r');
            }
        }
        while is_ident_continue(self.peek()) {
            ident.push(ascii(self.peek()));
            self.advance()?;
        }
        Some(ident)
    }

    fn rest_of_word(&mut self) -> Option<()> {
        while is_ident_continue(self.peek()) {
            self.advance()?;
        }
        Some(())
    }

    fn char_literal(&mut self) -> Option<()> {
        self.advance()?;
        while !self.at_end() {
            let c = self.peek();
            if is_newline(c) {
                return None;
            }
            self.advance()?;
            if is(c, b'\'') {
                return Some(());
            }
            if is(c, b'\\') {
                if self.at_end() || is_newline(self.peek()) {
                    return None;
                }
                self.advance()?;
            }
        }
        None
    }

    /// `"..."`, and with interpolation also `"""..."""`. There is no `b"""` and no `c"""`.
    fn string(&mut self, depth: usize, interpolation: bool) -> Option<()> {
        self.advance()?;
        let mut block = false;
        if self.sees(b'"') {
            self.advance()?;
            if !self.sees(b'"') {
                return Some(());
            }
            if !interpolation {
                return None;
            }
            self.advance()?;
            block = true;
        }
        let mut quotes = 0;
        while !self.at_end() {
            let c = ascii(self.peek());
            self.advance()?;
            if c == b'"' {
                quotes += 1;
                if !block || quotes == 3 {
                    return Some(());
                }
                continue;
            }
            quotes = 0;
            if c == b'\\' {
                if self.at_end() {
                    return None;
                }
                self.advance()?;
            } else if c == b'$' && interpolation {
                if self.sees(b'$') {
                    self.advance()?;
                } else if self.sees(b'{') {
                    self.balanced(b'{', depth + 1)?;
                }
            }
        }
        None
    }

    /// `(...)`, `[...]` or `{...}`, without the delimiters in its strings, characters and comments.
    fn balanced(&mut self, open: u8, depth: usize) -> Option<()> {
        if depth >= MAX_NEST_DEPTH {
            return None;
        }
        let mut stack = Stack::default();
        stack.push(open)?;
        self.advance()?;
        while !self.at_end() && stack.length > 0 {
            let c = self.peek();
            match ascii(c) {
                b'"' => self.string(depth + stack.length, true)?,
                b'\'' => self.char_literal()?,
                b'/' => {
                    self.advance()?;
                    if self.sees(b'/') {
                        self.line()?;
                    }
                }
                b'r' => {
                    self.advance()?;
                    if !self.raw_string_after_r()? {
                        self.rest_of_word()?;
                    }
                }
                b'b' | b'c' => {
                    self.advance()?;
                    if self.sees(b'"') {
                        self.string(depth + stack.length, false)?;
                    } else {
                        self.rest_of_word()?;
                    }
                }
                _ if is_ident_start(c) => self.rest_of_word()?,
                open @ (b'(' | b'[' | b'{') => {
                    if depth + stack.length >= MAX_NEST_DEPTH {
                        return None;
                    }
                    stack.push(open)?;
                    self.advance()?;
                }
                close @ (b')' | b']' | b'}') => {
                    let open = match close {
                        b')' => b'(',
                        b']' => b'[',
                        _ => b'{',
                    };
                    if stack.pop() != Some(open) {
                        return None;
                    }
                    self.advance()?;
                }
                _ => self.advance()?,
            }
        }
        (stack.length == 0).then_some(())
    }

    /// The `{ a, b.c }` of `from { ... }` and `fails { ... }`. `=>` and `:` end it, so that a closure
    /// and a struct literal are given up at once.
    fn brace_list(&mut self) -> Option<()> {
        self.expect(b'{')?;
        loop {
            self.trivia()?;
            if self.sees(b'}') {
                return self.advance();
            }
            self.ident()?;
            self.trivia()?;
            while self.sees(b'.') {
                self.advance()?;
                self.trivia()?;
                self.ident()?;
                self.trivia()?;
            }
            if self.sees(b',') {
                self.advance()?;
            }
        }
    }
}

/// Keep only the prefix needed for keyword comparisons, but count the entire identifier.
#[derive(Default)]
struct Ident {
    raw: bool,
    text: [u8; 8],
    length: usize,
}

impl Ident {
    fn push(&mut self, byte: u8) {
        if let Some(slot) = self.text.get_mut(self.length) {
            *slot = byte;
        }
        self.length = self.length.saturating_add(1);
    }

    fn is(&self, word: &str) -> bool {
        !self.raw && self.text.get(..self.length) == Some(word.as_bytes())
    }
}

/// Open delimiters.
struct Stack {
    open: [u8; MAX_NEST_DEPTH],
    length: usize,
}

impl Default for Stack {
    fn default() -> Self {
        Self {
            open: [0; MAX_NEST_DEPTH],
            length: 0,
        }
    }
}

impl Stack {
    fn push(&mut self, byte: u8) -> Option<()> {
        *self.open.get_mut(self.length)? = byte;
        self.length += 1;
        Some(())
    }

    fn pop(&mut self) -> Option<u8> {
        self.length = self.length.checked_sub(1)?;
        Some(self.open[self.length])
    }

    fn last(&self) -> Option<u8> {
        self.length.checked_sub(1).map(|top| self.open[top])
    }
}

/// What came before a token in a closure header, as far as it decides what may follow.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Previous {
    Other,
    Dot,
    /// `from` or `fails`, where a `{` opens a list.
    BraceKeyword,
    /// A place where `|` opens a closure type.
    PipeOpen,
    /// The same, but only on this line.
    PipeOpenOnLine,
}

/// Recognize candidate closure headers (`=>`, `params =>`, `(params) -> R =>`).
/// The grammar validates the full header.
fn closure_header(ahead: &mut Ahead<'_, '_>) -> Option<()> {
    ahead.trivia()?;
    let mut previous = Previous::Other;
    // The parameters are in parentheses, and their end has not been reached.
    let mut in_parameters = false;
    if ahead.sees(b'=') {
        return arrow(ahead);
    }
    if ahead.sees(b'(') {
        in_parameters = true;
    } else {
        let word = ahead.ident()?;
        if word.is("mut") || word.is("move") {
            ahead.trivia()?;
            ahead.ident()?;
        }
        ahead.trivia()?;
        match ascii(ahead.peek()) {
            b'=' => return arrow(ahead),
            b',' => ahead.advance()?,
            b':' => {
                ahead.advance()?;
                if ahead.sees(b':') {
                    return None;
                }
                previous = Previous::PipeOpen;
            }
            _ => return None,
        }
    }

    // Open `(`, `[` and `<`. A `[` becomes `;` after the semicolon of an array length.
    let mut stack = Stack::default();
    let mut pipes = 0;
    loop {
        let saw_newline = ahead.trivia()?;
        if saw_newline && previous == Previous::PipeOpenOnLine {
            previous = Previous::Other;
        }
        let c = ahead.peek();
        let mut next = Previous::Other;
        match ascii(c) {
            b'=' => {
                arrow(ahead)?;
                return (stack.length == 0 && pipes == 0).then_some(());
            }
            b'{' => {
                if previous != Previous::BraceKeyword {
                    return None;
                }
                ahead.brace_list()?;
            }
            b'$' => {
                ahead.advance()?;
                ahead.trivia()?;
                if ahead.sees(b'(') {
                    ahead.balanced(b'(', stack.length)?;
                } else {
                    ahead.ident()?;
                }
            }
            open @ (b'(' | b'[' | b'<') => {
                stack.push(open)?;
                ahead.advance()?;
            }
            close @ (b')' | b']' | b'>') => {
                match (stack.pop()?, close) {
                    (b'(', b')') | (b'[' | b';', b']') | (b'<', b'>') => ahead.advance()?,
                    _ => return None,
                }
                if stack.length == 0 && in_parameters {
                    ahead.trivia()?;
                    ahead.expect(b'-')?;
                    ahead.expect(b'>')?;
                    in_parameters = false;
                    next = Previous::PipeOpen;
                }
            }
            b';' => {
                if stack.pop()? != b'[' {
                    return None;
                }
                stack.push(b';')?;
                ahead.advance()?;
            }
            b'|' => {
                ahead.advance()?;
                if ahead.sees(b'|') {
                    // `||` is a whole closure type without parameters.
                    ahead.advance()?;
                } else if stack.length == 0 {
                    if matches!(previous, Previous::PipeOpen | Previous::PipeOpenOnLine) {
                        if pipes >= MAX_NEST_DEPTH {
                            return None;
                        }
                        pipes += 1;
                    } else {
                        pipes = pipes.checked_sub(1)?;
                    }
                }
            }
            b'-' => {
                ahead.advance()?;
                ahead.expect(b'>')?;
                if stack.length == 0 {
                    next = Previous::PipeOpen;
                }
            }
            b':' => {
                ahead.advance()?;
                if ahead.sees(b':') {
                    return None;
                }
                if stack.length == 0 {
                    next = Previous::PipeOpen;
                }
            }
            b'.' => {
                ahead.advance()?;
                if ahead.sees(b'.') {
                    return None;
                }
                next = Previous::Dot;
            }
            b',' => ahead.advance()?,
            b'0'..=b'9' => {
                if !matches!(stack.last(), Some(b'<' | b';')) {
                    return None;
                }
                ahead.rest_of_word()?;
            }
            _ if is_ident_start(c) => {
                let word = ahead.ident()?;
                if previous != Previous::Dot {
                    if word.is("from") || word.is("fails") {
                        next = Previous::BraceKeyword;
                    } else if stack.length == 0 && (word.is("mut") || word.is("move")) {
                        next = Previous::PipeOpen;
                    } else if stack.length == 0 && word.is("view") {
                        next = Previous::PipeOpenOnLine;
                    }
                }
            }
            _ => return None,
        }
        previous = next;
    }
}

/// The `=>` that ends a closure header. Its `>` is not read.
fn arrow(ahead: &mut Ahead<'_, '_>) -> Option<()> {
    ahead.advance()?;
    ahead.sees(b'>').then_some(())
}
