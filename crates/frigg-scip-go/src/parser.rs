//! Reads Go files, also those that somebody is in the middle of changing.
//!
//! Every bracket already knows its end, so a mistake inside of a block does not reach further than
//! the block. The names in what is left out are kept, because they can be declarations.

use std::mem::{replace, take};

use crate::ast::{
    After, Arm, Binary, Block, Clause, Decl, DeclData, Direction, Element, Expr, Fields, File,
    First, For, Function, Ident, If, Import, ImportKind, Interface, Literal, Method, Named, Params,
    Range, Receiver, Signature, Stmt, Struct, Switch, TypeSwitch, Unary,
};
use crate::lexer::{Tok, Token};
use crate::names::Name;

/// How many tokens a declaration can have if several names get their types from it.
const MAX_SHARED: usize = 500;

/// How deep code can be nested. What is deeper is left out.
const MAX_DEPTH: u32 = 150;

struct Parser<'t> {
    text: &'t str,
    tokens: &'t [Token],
    at: usize,
    /// The tokens from here on belong to what is around.
    limit: usize,
    /// Whether to leave out what other files cannot see.
    is_brief: bool,
    depth: u32,
    /// Whether `T {` starts a literal and not the block of a statement.
    allows_literals: bool,
    /// Whether this is inside of a function or a value.
    is_hidden: bool,
    /// How many struct and interface types of the declaration other files can see.
    literals: u32,
    /// Names in what the block left out so far.
    skipped: Vec<Name>,
    /// Whether this is directly between the brackets of parameters.
    is_in_params: bool,
    /// The bracket around that misses its end, unless another kind of bracket is in between.
    unclosed: Option<Tok>,
    /// Whether a constant before the current one has a value.
    has_value: bool,
    /// How many mistakes there are so far.
    mistakes: u32,
    /// How many tokens were left out because nobody asks for them.
    left_out: usize,
    /// Names that a statement without its block can declare.
    unclear: Vec<Name>,
    /// How many names with a text there are so far.
    names: u32,
}

/// Reads the declarations of a file, or everything in it.
pub(crate) fn parse(text: &str, tokens: &[Token], is_brief: bool) -> File {
    let mut parser = Parser {
        text,
        limit: tokens.len(),
        tokens,
        at: 0,
        is_brief,
        depth: 0,
        allows_literals: true,
        is_hidden: false,
        literals: 0,
        skipped: Vec::new(),
        is_in_params: false,
        unclosed: None,
        has_value: false,
        mistakes: 0,
        left_out: 0,
        unclear: Vec::new(),
        names: 0,
    };
    parser.file()
}

/// The comments that hold the build constraint: `//go:build` alone, or all `// +build` lines.
///
/// The old lines only count before any other kind of comment, and if an empty line comes after them.
/// `go list` was asked for all of this.
fn constraint(header: &str) -> Box<str> {
    let after = |text: &str, keyword: &str| {
        let rest = text.strip_prefix(keyword)?;
        let is_word = rest.is_empty() || rest.starts_with(char::is_whitespace);
        is_word.then(|| rest.trim().to_owned())
    };
    let mut new = None;
    let (mut old, mut waiting) = (String::new(), String::new());
    let (mut is_start, mut is_comment) = (true, false);
    for line in header.trim_start_matches('\u{feff}').lines() {
        let mut line = line.trim();
        if !is_comment && line.is_empty() {
            old.push_str(&take(&mut waiting));
            continue;
        }
        if !is_comment && let Some(text) = line.strip_prefix("//") {
            if let Some(constraint) = after(text, "go:build") {
                // Go does not accept two, and neither does it accept an empty one.
                new = Some(new.map_or(constraint, |_| String::new()));
            }
            if is_start && let Some(words) = after(text.trim_start(), "+build") {
                waiting.push_str(&words);
                waiting.push('\n');
            }
            continue;
        }
        is_start = false;
        waiting.clear();
        loop {
            if is_comment {
                let Some((_, rest)) = line.split_once("*/") else {
                    break;
                };
                (line, is_comment) = (rest.trim_start(), false);
            }
            let Some(rest) = line.strip_prefix("/*") else {
                break;
            };
            (line, is_comment) = (rest, true);
        }
    }
    match new {
        Some(constraint) => format!("//go:build {constraint}").into(),
        None => old.into(),
    }
}

/// The name of an embedded field with this type.
fn last_name(mut ty: &Expr) -> Option<Ident> {
    loop {
        match (&ty.first, &ty.after[..]) {
            (_, [.., After::Selector(name)] | [.., After::Selector(name), After::Index(_)]) => {
                return Some(*name);
            }
            (First::Ident(name), [] | [After::Index(_)]) => return Some(*name),
            (First::Star(inner) | First::Paren(inner), []) => ty = inner,
            _ => return None,
        }
    }
}

/// Whether braces after an operand can belong to a literal of this type.
fn is_literal_type(operand: &Expr, allows_names: bool) -> bool {
    let after = match &operand.after[..] {
        [after @ .., After::Index(_)] => after,
        after => after,
    };
    match (&operand.first, after) {
        (First::Ident(_), [] | [After::Selector(_) | After::Unsettled(_)]) => allows_names,
        (First::Array { .. } | First::SliceOf(_) | First::Map { .. } | First::Struct(_), []) => {
            operand.after.is_empty()
        }
        _ => false,
    }
}

/// The names that the start of a statement declares, or can declare once it is finished.
fn declared_names(stmt: &Stmt) -> impl Iterator<Item = Name> {
    let named = match stmt {
        Stmt::Decl(decl) => &decl.names[..],
        _ => &[],
    };
    let exprs = match stmt {
        Stmt::Expr(expr) => std::slice::from_ref(expr),
        Stmt::Assign { left, .. } | Stmt::Define { left, .. } => left,
        Stmt::Range(range) => &range.left,
        _ => &[],
    };
    let idents = exprs.iter().filter_map(Expr::as_ident);
    let idents = idents.chain(named.iter().map(|name| name.ident));
    idents.map(|ident| ident.name)
}

/// Leaves out the type and values of something, because the rest of them is somewhere else.
fn forget(decl: &mut Decl) {
    let unknown = First::Unknown.into();
    match &mut decl.data {
        DeclData::Function { .. } => {}
        DeclData::Type { ty, .. } => *ty = unknown,
        DeclData::Var { ty, values } | DeclData::Const { ty, values, .. } => {
            *ty = Some(unknown);
            values.clear();
        }
    }
}

/// The bracket that belongs to an opening one.
fn closing(opening: Tok) -> Tok {
    match opening {
        Tok::OpenParen => Tok::CloseParen,
        Tok::OpenBracket => Tok::CloseBracket,
        _ => Tok::CloseBrace,
    }
}

fn is_line_end(kind: Tok) -> bool {
    matches!(kind, Tok::Newline | Tok::Semicolon)
}

impl Parser<'_> {
    fn kind(&self) -> Tok {
        self.kind_at(0)
    }

    fn kind_at(&self, offset: usize) -> Tok {
        match self.at + offset < self.limit {
            true => self.tokens[self.at + offset].kind,
            false => Tok::End,
        }
    }

    fn next(&mut self) {
        self.at = (self.at + 1).min(self.limit);
    }

    fn eat(&mut self, kind: Tok) -> bool {
        let is_next = self.kind() == kind;
        if is_next {
            self.next();
        }
        is_next
    }

    fn skip_lines(&mut self) {
        while is_line_end(self.kind()) {
            self.next();
        }
    }

    fn token_text(&self, number: usize) -> &str {
        let token = self.tokens[number];
        &self.text[token.start as usize..token.end as usize]
    }

    fn ident(&mut self) -> Option<Ident> {
        if self.kind() != Tok::Ident {
            return None;
        }
        let at = match self.is_brief {
            true => 0,
            false => self.tokens[self.at].start,
        };
        let name = Name::of(self.token_text(self.at));
        self.next();
        Some(Ident { name, at })
    }

    /// A name that is declared here.
    fn named(&mut self) -> Option<Named> {
        let number = self.at;
        let ident = self.ident()?;
        let text = self.token_text(number).into();
        self.names += 1;
        Some(Named { ident, text })
    }

    /// Leaves out a token that should not be there, and with an opening bracket everything up to its
    /// end.
    fn skip_one(&mut self) {
        self.mistakes += 1;
        let start = self.at;
        self.next();
        let token = self.tokens[start.min(self.tokens.len() - 1)];
        if matches!(
            token.kind,
            Tok::OpenParen | Tok::OpenBracket | Tok::OpenBrace
        ) {
            self.leave(token.kind, token.end as usize);
        }
        if self.is_brief {
            return;
        }
        if token.kind == Tok::Define {
            // The names before it were read as the value of a line that is not finished.
            let before = self.tokens[..start].iter().rev();
            let names = before.take_while(|token| matches!(token.kind, Tok::Ident | Tok::Comma));
            return self.skip_names(start - names.count());
        }
        for number in start..self.at {
            if self.can_declare(number) {
                self.skipped.push(Name::of(self.token_text(number)));
            }
        }
    }

    /// Keeps all names from a token up to here as something that can be declared there.
    fn skip_names(&mut self, start: usize) {
        if self.is_brief {
            return;
        }
        for number in start..self.at {
            if self.tokens[number].kind == Tok::Ident {
                self.skipped.push(Name::of(self.token_text(number)));
            }
        }
    }

    /// Leaves out what is in a bracket, because nobody asks for it.
    fn skip_inside(&mut self) {
        let start = self.at;
        let token = self.tokens[start];
        self.at += 1;
        self.leave(token.kind, token.end as usize);
        self.left_out += self.at - start;
    }

    /// Whether a token that is left out can be a name that is declared there.
    fn can_declare(&self, number: usize) -> bool {
        /// How far to look for the end or start of names with commas between them.
        const NEAR: usize = 16;
        if self.tokens[number].kind != Tok::Ident {
            return false;
        }
        let is_list = |token: &&Token| matches!(token.kind, Tok::Ident | Tok::Comma);
        let after = &self.tokens[number..];
        let before = self.tokens[..number].iter().rev();
        let next = after.iter().take(NEAR).find(|token| !is_list(token));
        let last = before.take(NEAR).find(|token| !is_list(token));
        self.is_in_params
            || next.is_some_and(|token| token.kind == Tok::Define)
            || last.is_some_and(|token| matches!(token.kind, Tok::Const | Tok::Type | Tok::Var))
    }

    /// Goes on after a bracket that ends at this token. It can miss its closing one.
    fn leave(&mut self, opening: Tok, end: usize) {
        self.at = end.clamp(self.at, self.limit);
        let is_closed = self.eat(closing(opening));
        self.mistakes += u32::from(!is_closed);
    }

    /// Something that is no Go, where something else has to be.
    fn unknown(&mut self) -> Expr {
        self.mistakes += 1;
        First::Unknown.into()
    }

    /// Gives back what was read, unless something follows that cannot come after it. Then a mistake
    /// is around, and the names can mean anything.
    fn followed(&mut self, expr: Expr, by: &[Tok]) -> Expr {
        match self.kind() {
            Tok::Comma | Tok::End => expr,
            kind if by.contains(&kind) => expr,
            _ => self.unknown(),
        }
    }

    fn skip_until(&mut self, is_end: impl Fn(Tok) -> bool) {
        while self.kind() != Tok::End && !is_end(self.kind()) {
            self.skip_one();
        }
    }

    /// Goes on inside of a bracket, up to its end.
    fn inside<T>(&mut self, read: impl FnOnce(&mut Self) -> T) -> T {
        let opening = self.kind();
        let end = (self.tokens[self.at].end as usize).min(self.limit);
        self.next();
        let is_closed = end < self.limit && self.tokens[end].kind == closing(opening);
        let unclosed = match is_closed {
            true => self.unclosed.filter(|kind| *kind == opening),
            false => Some(opening),
        };
        let unclosed = replace(&mut self.unclosed, unclosed);
        let limit = replace(&mut self.limit, end.max(self.at));
        let allows_literals = replace(&mut self.allows_literals, true);
        let value = read(self);
        self.skip_until(|_| false);
        self.allows_literals = allows_literals;
        self.unclosed = unclosed;
        self.limit = limit;
        self.leave(opening, end);
        value
    }

    /// Reads what commas separate, up to the end of a bracket.
    fn separated(&mut self, mut read: impl FnMut(&mut Self)) {
        loop {
            self.skip_lines();
            if self.kind() == Tok::End {
                return;
            }
            let start = self.at;
            read(self);
            // Go wants a comma at the end of a line. These can be the statements of a block.
            self.mistakes += u32::from(self.kind() == Tok::Newline);
            self.skip_lines();
            if self.kind() != Tok::End && !self.eat(Tok::Comma) {
                self.skip_until(|kind| kind == Tok::Comma);
                self.eat(Tok::Comma);
            }
            if self.at == start {
                self.skip_one();
            }
        }
    }

    /// Runs what goes one level deeper, or leaves out the rest of the bracket or block.
    fn deeper<T>(&mut self, too_deep: T, read: impl FnOnce(&mut Self) -> T) -> T {
        if self.depth >= MAX_DEPTH {
            self.mistakes += 1;
            let start = self.at;
            self.skip_until(|_| false);
            // What declares a name is not looked for here.
            self.skip_names(start);
            return too_deep;
        }
        self.depth += 1;
        let value = read(self);
        self.depth -= 1;
        value
    }

    /// Runs what other files cannot see.
    fn hidden<T>(&mut self, read: impl FnOnce(&mut Self) -> T) -> T {
        let is_hidden = replace(&mut self.is_hidden, true);
        let value = read(self);
        self.is_hidden = is_hidden;
        value
    }

    fn literal(&mut self) -> Option<u32> {
        if self.is_hidden {
            return None;
        }
        self.literals += 1;
        Some(self.literals - 1)
    }

    // Files

    fn file(&mut self) -> File {
        self.skip_lines();
        let first = self.tokens[self.at].start as usize;
        let constraint = constraint(&self.text[..first]);
        let mut package = None;
        if self.eat(Tok::Package) {
            package = self.named();
        }
        self.mistakes += u32::from(package.is_none());
        let mut imports = Vec::new();
        let mut decls = Vec::new();
        while self.kind() != Tok::End {
            self.literals = 0;
            match self.kind() {
                Tok::Newline | Tok::Semicolon => self.next(),
                Tok::Import => self.group(|parser, _| imports.extend(parser.import())),
                Tok::Func => decls.extend(self.function()),
                keyword @ (Tok::Const | Tok::Type | Tok::Var) => {
                    let start = decls.len();
                    let is_alone = self.is_alone();
                    self.group(|parser, iota| {
                        parser.literals = 0;
                        decls.extend(parser.spec(keyword, iota));
                    });
                    if self.has_rest() {
                        if is_alone {
                            // The name is missing, and this is the inside of the declaration.
                            decls.truncate(start);
                        }
                        decls[start..].iter_mut().for_each(forget);
                    }
                }
                _ => self.skip_until(|kind| kind == Tok::Newline),
            }
            self.skipped.clear();
            self.unclear.clear();
        }
        File {
            package,
            constraint,
            imports,
            decls,
            is_whole: self.mistakes == 0,
            names: self.names,
        }
    }

    /// Whether the line ends after this token.
    fn is_alone(&self) -> bool {
        let next = self.tokens[(self.at + 1).min(self.tokens.len() - 1)];
        let end = self.tokens[self.at].end as usize;
        self.text[end..(next.start as usize).max(end)].contains('\n')
    }

    /// Reads one or, in parentheses, several of what follows a keyword.
    fn group(&mut self, mut read: impl FnMut(&mut Self, u32)) {
        self.next();
        self.has_value = false;
        if self.kind() != Tok::OpenParen {
            read(self, 0);
            return self.end_of_line();
        }
        self.inside(|parser| {
            let mut number = 0;
            loop {
                parser.skip_lines();
                if parser.kind() == Tok::End {
                    break;
                }
                let start = parser.at;
                read(parser, number);
                parser.end_of_line();
                if parser.at == start {
                    parser.skip_one();
                }
                number += 1;
            }
        });
        self.end_of_line();
    }

    fn end_of_line(&mut self) {
        if !is_line_end(self.kind()) {
            // With a mistake in the line, a `;` can belong to something like `for`.
            self.skip_until(|kind| matches!(kind, Tok::Newline | Tok::Case | Tok::Default));
        }
        self.next_line();
    }

    fn next_line(&mut self) {
        if is_line_end(self.kind()) {
            self.next();
        }
    }

    fn import(&mut self) -> Option<Import> {
        let kind = match self.kind() {
            Tok::Dot => {
                self.next();
                ImportKind::Dot
            }
            Tok::Ident => match self.ident()? {
                ident if ident.name.is_blank() => ImportKind::Blank,
                ident => ImportKind::Named(ident),
            },
            _ => ImportKind::Plain,
        };
        if self.kind() != Tok::Text {
            self.mistakes += 1;
            return None;
        }
        let text = self.token_text(self.at);
        let path = text.get(1..text.len() - 1)?.into();
        let at = match self.is_brief {
            true => 0,
            false => self.tokens[self.at].start + 1,
        };
        self.next();
        Some(Import { path, at, kind })
    }

    // Declarations

    /// Reads names with commas between them.
    fn names(&mut self) -> Vec<Named> {
        let mut names = Vec::new();
        while let Some(name) = self.named() {
            names.push(name);
            if !self.eat(Tok::Comma) {
                break;
            }
        }
        names
    }

    /// Leaves out a declaration that ends after its names. Somebody can still be writing them.
    fn unfinished(&mut self, names: &[Named]) -> Option<Decl> {
        self.mistakes += 1;
        self.unclear
            .extend(names.iter().map(|name| name.ident.name));
        None
    }

    fn spec(&mut self, keyword: Tok, iota: u32) -> Option<Decl> {
        if keyword == Tok::Type {
            return self.type_spec();
        }
        let start = self.at - self.left_out;
        let names = self.names();
        let is_repeated = self.has_value && keyword == Tok::Const;
        let ends = matches!(self.kind(), Tok::Newline | Tok::Semicolon | Tok::End);
        let has_more = self.starts_type() || self.kind() == Tok::Assign || ends && is_repeated;
        if names.is_empty() || !has_more {
            return self.unfinished(&names);
        }
        let ty = self.starts_type().then(|| self.ty());
        let mut values = match self.eat(Tok::Assign) {
            true => self.expr_list(),
            false => Vec::new(),
        };
        if !values.is_empty() && !matches!(self.kind(), Tok::End | Tok::Newline | Tok::Semicolon) {
            // They can be the names of a definition in the next line.
            values = vec![self.unknown()];
        }
        let data = match keyword {
            Tok::Const => {
                let has_own = ty.is_some() || !values.is_empty();
                self.has_value |= has_own;
                DeclData::Const {
                    ty,
                    values,
                    iota,
                    repeats: !has_own,
                }
            }
            _ => DeclData::Var { ty, values },
        };
        let is_long = self.at - self.left_out - start > MAX_SHARED;
        Some(Decl {
            names,
            data,
            is_long,
        })
    }

    fn type_spec(&mut self) -> Option<Decl> {
        let Some(name) = self.named() else {
            return self.unfinished(&[]);
        };
        let mistakes = self.mistakes;
        let params = match self.kind() == Tok::OpenBracket && self.has_type_params() {
            true => self.type_params(),
            false => Vec::new(),
        };
        let is_alias = self.eat(Tok::Assign);
        if !self.starts_type() || self.mistakes != mistakes {
            return self.unfinished(&[name]);
        }
        let ty = self.ty();
        let ty = self.followed(ty, &[Tok::Newline, Tok::Semicolon]);
        Some(Decl {
            names: vec![name],
            data: DeclData::Type {
                params,
                ty,
                is_alias,
            },
            is_long: false,
        })
    }

    /// Tells `type T[P any] …` from `type T [N]int`.
    fn has_type_params(&self) -> bool {
        if self.kind_at(1) != Tok::Ident {
            return false;
        }
        match self.kind_at(2) {
            Tok::Comma
            // Somebody is still writing the list.
            | Tok::Newline
            | Tok::End
            | Tok::Ident
            | Tok::Func
            | Tok::Map
            | Tok::Chan
            | Tok::Struct
            | Tok::Interface
            | Tok::Tilde
            | Tok::OpenBracket
            | Tok::Arrow => true,
            // `[P *C]` could be both, and then it is the length of an array.
            Tok::Star | Tok::OpenParen => {
                let end = self.tokens[self.at].end as usize;
                let mut at = self.at + 2;
                while at < end.min(self.limit) {
                    let token = self.tokens[at];
                    match token.kind {
                        Tok::Comma
                        | Tok::Tilde
                        | Tok::Struct
                        | Tok::Interface
                        | Tok::Map
                        | Tok::Func
                        | Tok::Chan => return true,
                        Tok::OpenParen | Tok::OpenBracket | Tok::OpenBrace => {
                            at = (token.end as usize).max(at);
                        }
                        _ => {}
                    }
                    at += 1;
                }
                false
            }
            _ => false,
        }
    }

    fn function(&mut self) -> Option<Decl> {
        self.next();
        let mistakes = self.mistakes;
        let receiver = match self.kind() == Tok::OpenParen {
            true => self.receiver(),
            false => None,
        };
        let name = self.named();
        let type_params = match self.kind() == Tok::OpenBracket {
            true => self.type_params(),
            false => Vec::new(),
        };
        // With a mistake up to here, any name can be the one of a type parameter.
        let has_more = self.kind() == Tok::OpenParen && self.mistakes == mistakes;
        let Some(name) = name.filter(|_| has_more) else {
            self.skip_until(is_line_end);
            return self.unfinished(&[]);
        };
        let start = self.at;
        let mut signature = self.whole_signature(&[Tok::OpenBrace, Tok::Newline, Tok::Semicolon]);
        let mut body = None;
        if self.kind() != Tok::OpenBrace {
            // Something is wrong with the signature, or the function is written in assembly.
            self.skip_until(|kind| is_line_end(kind) || kind == Tok::OpenBrace);
        }
        let has_body = self.kind() == Tok::OpenBrace;
        if has_body {
            if self.mistakes != mistakes {
                self.skip_names(start);
            }
            match self.is_brief {
                true => self.skip_inside(),
                // Parameters that could not be read can be used in the body.
                false => body = Some(self.hidden(Self::block_with_skipped)),
            }
        }
        let is_closed = self.tokens[self.at - 1].kind == Tok::CloseBrace;
        // With another block after it, the first one can be a result like `struct { … }`.
        let knows_results = has_body && self.kind() != Tok::OpenBrace;
        self.next_line();
        let has_rest = self.has_rest();
        if !is_closed || has_rest {
            // A brace is missing somewhere, so nobody knows which blocks the names are in.
            body = None;
        }
        if has_rest && !knows_results {
            // Something of the line is missing, and results can be in it.
            let names = vec![Ident::none()];
            let ty = First::Unknown.into();
            signature.results = vec![Params { names, ty }];
        }
        Some(Decl {
            names: vec![name],
            data: DeclData::Function {
                receiver: receiver.map(Box::new),
                type_params,
                signature,
                body: body.map(Box::new),
            },
            is_long: false,
        })
    }

    /// Whether what follows can be the rest of the declaration before it, which ended too early.
    fn has_rest(&mut self) -> bool {
        self.skip_lines();
        let token = self.tokens[self.at.min(self.tokens.len() - 1)];
        let start = token.start as usize;
        let is_first = start == 0 || self.text.as_bytes()[start - 1] == b'\n';
        let is_declaration = matches!(
            token.kind,
            Tok::Const | Tok::End | Tok::Func | Tok::Import | Tok::Type | Tok::Var
        );
        // At the start of a line, somebody can be writing the keyword of the next one.
        !is_declaration && !(is_first && token.kind == Tok::Ident)
    }

    fn receiver(&mut self) -> Option<Receiver> {
        let receiver = self.inside(|parser| {
            let mut name = Ident::none();
            let is_named = parser.kind() == Tok::Ident
                && !matches!(parser.kind_at(1), Tok::End | Tok::OpenBracket);
            if is_named {
                name = parser.ident()?;
            }
            let mut is_pointer = false;
            let mut brackets = 0;
            while matches!(parser.kind(), Tok::Star | Tok::OpenParen) {
                match parser.kind() {
                    Tok::Star => is_pointer = true,
                    _ => brackets += 1,
                }
                parser.at += 1;
            }
            let base = parser.named()?;
            let mut params = Vec::new();
            if parser.kind() == Tok::OpenBracket {
                parser.inside(|parser| {
                    parser.separated(|parser| params.extend(parser.ident()));
                });
            }
            while brackets > 0 && parser.eat(Tok::CloseParen) {
                brackets -= 1;
            }
            if parser.is_brief {
                name = Ident::none();
            }
            Some(Receiver {
                name,
                base,
                params,
                is_pointer,
            })
        });
        self.mistakes += u32::from(receiver.is_none());
        receiver
    }

    fn type_params(&mut self) -> Vec<Params> {
        self.inside(|parser| parser.params(true)).0
    }

    fn signature(&mut self) -> Signature {
        let mut params = (Vec::new(), false);
        match self.kind() {
            Tok::OpenParen => params = self.inside(|parser| parser.params(false)),
            _ => self.mistakes += 1,
        }
        let mut results = Vec::new();
        if self.kind() == Tok::OpenParen {
            results = self.inside(|parser| parser.params(false)).0;
        } else if self.starts_type() {
            results.push(Params {
                names: vec![Ident::none()],
                ty: self.ty(),
            });
        }
        Signature {
            params: params.0,
            results,
            is_variadic: params.1,
        }
    }

    /// A signature with nothing after it but these.
    fn whole_signature(&mut self, by: &[Tok]) -> Signature {
        let mut signature = self.signature();
        if let [result] = &mut signature.results[..] {
            let ty = replace(&mut result.ty, First::Unknown.into());
            result.ty = self.followed(ty, by);
        }
        signature
    }

    /// The token that comes after a bracket and everything in it.
    fn after_bracket(&self, number: usize) -> usize {
        let end = (self.tokens[number].end as usize).max(number + 1);
        end + usize::from(self.has_end(number))
    }

    /// Whether the bracket at a token has a closing one.
    fn has_end(&self, number: usize) -> bool {
        let opening = self.tokens[number];
        let last = self.tokens.get(opening.end as usize);
        last.is_some_and(|last| last.kind == closing(opening.kind))
    }

    /// Whether a bracket after a name belongs to the type of something with this name, as in
    /// `a [3]int`, and not to the name, as in `List[int]`. `is_end` tells what follows a type.
    fn is_array_after_name(&self, is_end: impl Fn(Tok) -> bool) -> bool {
        if self.kind_at(2) == Tok::CloseBracket {
            return true;
        }
        if !self.has_end(self.at + 1) {
            // It is more likely that somebody writes the type of a name.
            return true;
        }
        let after = self.after_bracket(self.at + 1);
        let kind = match after < self.limit {
            true => self.tokens[after].kind,
            false => Tok::End,
        };
        kind != Tok::End && !is_end(kind)
    }

    /// Reads parameters, and whether the last one takes any number of values.
    fn params(&mut self, are_types: bool) -> (Vec<Params>, bool) {
        // Without a type if it is a name or a type.
        let mut entries = Vec::<(Ident, Option<Expr>)>::new();
        let is_around = replace(&mut self.is_in_params, true);
        let mut is_variadic = false;
        let mut has_names = are_types;
        self.separated(|parser| {
            let mut name = Ident::none();
            if parser.kind() == Tok::Ident {
                let is_end = |kind| matches!(kind, Tok::Comma | Tok::End) || is_line_end(kind);
                let is_named = match parser.kind_at(1) {
                    Tok::Dot => false,
                    kind if is_end(kind) => {
                        entries.extend(parser.ident().map(|name| (name, None)));
                        return;
                    }
                    Tok::OpenBracket => are_types || parser.is_array_after_name(is_end),
                    _ => true,
                };
                if is_named {
                    name = parser.ident().unwrap_or(name);
                    has_names = true;
                }
            }
            is_variadic = parser.eat(Tok::Ellipsis);
            let ty = match are_types {
                true => parser.constraint(),
                false => parser.ty(),
            };
            let ty = parser.followed(ty, &[]);
            entries.push((name, Some(ty)));
        });
        // What is left over before the bracket ends also belongs to it.
        self.skip_until(|_| false);
        self.is_in_params = is_around;
        let end = self.tokens.get(self.limit).map(|token| token.kind);
        let is_closed = matches!(end, Some(Tok::CloseParen | Tok::CloseBracket));

        let mut all = Vec::new();
        let mut names = Vec::new();
        for (name, ty) in entries {
            let ty = match (ty, has_names) {
                (None, true) => {
                    names.push(name);
                    continue;
                }
                (Some(ty), _) => {
                    names.push(name);
                    ty
                }
                (None, false) => {
                    names.push(Ident::none());
                    match is_closed {
                        true => First::Ident(name).into(),
                        // Its type can still come.
                        false => First::Unknown.into(),
                    }
                }
            };
            let names = take(&mut names);
            all.push(Params { names, ty });
        }
        if !names.is_empty() {
            // Either all have a name or none. With a mistake, nobody knows which are the names.
            self.mistakes += 1;
            let known = all.iter().flat_map(|params| &params.names).chain(&names);
            self.skipped.extend(known.map(|ident| ident.name));
            all.clear();
            let names = vec![Ident::none()];
            let ty = First::Unknown.into();
            all.push(Params { names, ty });
        }
        if !is_closed && !are_types {
            let names = vec![Ident::none()];
            let ty = First::Unknown.into();
            all.push(Params { names, ty });
        }
        // Another name for a parameter makes no difference to other files.
        if self.is_brief && !are_types {
            let names = all.iter_mut().flat_map(|params| &mut params.names);
            names.for_each(|name| *name = Ident::none());
        }
        (all, is_variadic)
    }

    // Types

    fn starts_type(&self) -> bool {
        matches!(
            self.kind(),
            Tok::Ident
                | Tok::Star
                | Tok::OpenBracket
                | Tok::OpenParen
                | Tok::Func
                | Tok::Map
                | Tok::Chan
                | Tok::Struct
                | Tok::Interface
                | Tok::Arrow
        )
    }

    fn ty(&mut self) -> Expr {
        match self.starts_type() {
            true => self.deeper_expr(Self::ty_here),
            false => self.unknown(),
        }
    }

    fn boxed_ty(&mut self) -> Box<Expr> {
        Box::new(self.ty())
    }

    fn ty_here(&mut self) -> Expr {
        match self.kind() {
            Tok::Ident => {
                let ident = self.ident().unwrap_or_else(Ident::none);
                let mut ty = Expr::from(First::Ident(ident));
                if self.kind() == Tok::Dot && self.kind_at(1) == Tok::Ident {
                    self.next();
                    ty.after.extend(self.ident().map(After::Selector));
                }
                if self.kind() == Tok::OpenBracket {
                    ty.after.push(After::Index(self.type_arguments()));
                }
                ty
            }
            Tok::Star => {
                self.next();
                First::Star(self.boxed_ty()).into()
            }
            Tok::OpenParen => First::Paren(self.inside(Self::boxed_ty)).into(),
            Tok::Func => {
                self.next();
                First::FunctionType(Box::new(self.signature())).into()
            }
            _ => self.type_literal(),
        }
    }

    fn type_arguments(&mut self) -> Vec<Expr> {
        let mut types = Vec::new();
        self.inside(|parser| {
            parser.separated(|parser| {
                let ty = parser.ty();
                types.push(parser.followed(ty, &[]));
            });
        });
        types
    }

    /// Types that start with a keyword or bracket, except functions.
    fn type_literal(&mut self) -> Expr {
        let first = match self.kind() {
            Tok::OpenBracket => {
                if self.kind_at(1) == Tok::CloseBracket {
                    self.next();
                    self.next();
                    return First::SliceOf(self.boxed_ty()).into();
                }
                let length = self.inside(|parser| match parser.eat(Tok::Ellipsis) {
                    true => None,
                    false => Some(Box::new(parser.expr())),
                });
                First::Array {
                    length,
                    element: self.boxed_ty(),
                }
            }
            Tok::Map => {
                self.next();
                let key = match self.kind() == Tok::OpenBracket {
                    true => self.inside(Self::boxed_ty),
                    false => Box::new(self.unknown()),
                };
                First::Map {
                    key,
                    value: self.boxed_ty(),
                }
            }
            Tok::Chan => {
                self.next();
                let direction = match self.eat(Tok::Arrow) {
                    true => Direction::Send,
                    false => Direction::Both,
                };
                First::Chan {
                    direction,
                    element: self.boxed_ty(),
                }
            }
            Tok::Arrow => {
                self.next();
                self.eat(Tok::Chan);
                First::Chan {
                    direction: Direction::Receive,
                    element: self.boxed_ty(),
                }
            }
            Tok::Struct => {
                self.next();
                let literal = self.literal();
                let mut fields = Vec::new();
                let is_whole = self.lines(|parser| fields.extend(parser.fields()));
                // Without a `}`, the last line can end in the middle of a name.
                let is_closed = self.tokens[self.at - 1].kind == Tok::CloseBrace;
                fields.pop_if(|fields| !is_closed && fields.is_embedded);
                First::Struct(Box::new(Struct {
                    fields,
                    is_whole,
                    literal,
                }))
            }
            Tok::Interface => self.interface(),
            _ => First::Unknown,
        };
        first.into()
    }

    /// Reads the parts of a struct or interface, which have a line each. Returns whether there is
    /// nothing else in it.
    fn lines(&mut self, mut read: impl FnMut(&mut Self)) -> bool {
        let mistakes = self.mistakes;
        if self.kind() != Tok::OpenBrace {
            self.mistakes += 1;
            return false;
        }
        self.inside(|parser| {
            loop {
                parser.skip_lines();
                if parser.kind() == Tok::End {
                    break;
                }
                let start = parser.at;
                read(parser);
                parser.end_of_line();
                if parser.at == start {
                    parser.skip_one();
                }
            }
        });
        self.mistakes == mistakes
    }

    fn fields(&mut self) -> Option<Fields> {
        let is_end = |kind| matches!(kind, Tok::End | Tok::Text | Tok::Bad) || is_line_end(kind);
        let is_named = self.kind() == Tok::Ident
            && match self.kind_at(1) {
                Tok::Dot => false,
                Tok::OpenBracket => self.is_array_after_name(is_end),
                kind => !is_end(kind),
            };
        let mut names = Vec::new();
        if is_named {
            names = self.names();
        }
        let start = self.at;
        let ty = self.ty();
        if !is_named {
            let ident = last_name(&ty)?;
            // The name is the last one outside of brackets.
            let mut last = start;
            let mut at = start;
            while at < self.at && self.tokens[at].kind != Tok::OpenBracket {
                if self.tokens[at].kind == Tok::Ident {
                    last = at;
                }
                at += 1;
            }
            let text = self.token_text(last).into();
            self.names += 1;
            names.push(Named { ident, text });
        }
        let ty = self.followed(ty, &[Tok::Text, Tok::Newline, Tok::Semicolon]);
        Some(Fields {
            names,
            ty,
            is_embedded: !is_named,
            has_tag: self.eat(Tok::Text),
        })
    }

    fn interface(&mut self) -> First {
        self.next();
        let literal = self.literal();
        let mut methods = Vec::new();
        let mut elements = Vec::new();
        let is_whole = self.lines(|parser| {
            if parser.kind() == Tok::Ident
                && parser.kind_at(1) == Tok::OpenParen
                && let Some(name) = parser.named()
            {
                let signature = parser.whole_signature(&[Tok::Newline, Tok::Semicolon]);
                methods.push(Method { name, signature });
            } else {
                let element = parser.constraint();
                elements.push(parser.followed(element, &[Tok::Newline, Tok::Semicolon]));
            }
        });
        let is_closed = self.tokens[self.at - 1].kind == Tok::CloseBrace;
        // The last line can end in the middle of a name.
        elements.pop_if(|_| !is_closed);
        First::Interface(Box::new(Interface {
            methods,
            elements,
            is_whole,
            literal,
        }))
    }

    /// A type, or several with `|` between them.
    fn constraint(&mut self) -> Expr {
        let mut all = self.constraint_term();
        while self.eat(Tok::Pipe) {
            let right = self.constraint_term();
            all.after.push(After::Binary {
                operator: Binary::Union,
                right,
            });
        }
        all
    }

    fn constraint_term(&mut self) -> Expr {
        if !self.eat(Tok::Tilde) {
            return self.ty();
        }
        let first = First::Unary {
            operator: Unary::Tilde,
            inner: self.boxed_ty(),
        };
        first.into()
    }

    // Expressions

    fn expr_list(&mut self) -> Vec<Expr> {
        let mut all = vec![self.expr()];
        while self.eat(Tok::Comma) {
            all.push(self.expr());
        }
        all
    }

    fn expr(&mut self) -> Expr {
        self.binary(1)
    }

    fn binary(&mut self, lowest: u32) -> Expr {
        let mut left = self.unary();
        loop {
            let (level, operator) = match self.kind() {
                Tok::Or => (1, Binary::Logic),
                Tok::And => (2, Binary::Logic),
                Tok::Compare => (3, Binary::Compare),
                Tok::Plus => (4, Binary::Add),
                Tok::Minus => (4, Binary::Subtract),
                Tok::Pipe => (4, Binary::Union),
                Tok::Caret => (4, Binary::Other),
                Tok::Star => (5, Binary::Multiply),
                Tok::Shift => (5, Binary::Shift),
                Tok::Times | Tok::Ampersand => (5, Binary::Other),
                _ => return left,
            };
            if level < lowest {
                return left;
            }
            self.next();
            let right = self.binary(level + 1);
            left.after.push(After::Binary { operator, right });
        }
    }

    fn unary(&mut self) -> Expr {
        self.deeper_expr(Self::unary_here)
    }

    fn deeper_expr(&mut self, read: impl FnOnce(&mut Self) -> Expr) -> Expr {
        let found = self.deeper(None, |parser| Some(read(parser)));
        found.unwrap_or_else(|| First::Unknown.into())
    }

    fn unary_here(&mut self) -> Expr {
        let operator = match self.kind() {
            Tok::Plus | Tok::Minus | Tok::Caret => Unary::Number,
            Tok::Not => Unary::Not,
            Tok::Ampersand => Unary::Address,
            Tok::Tilde => Unary::Tilde,
            Tok::Arrow if self.kind_at(1) == Tok::Chan => {
                let ty = self.type_literal();
                return self.after_operand(ty);
            }
            Tok::Arrow => Unary::Receive,
            Tok::Star => {
                self.next();
                return First::Star(Box::new(self.unary())).into();
            }
            _ => {
                let operand = self.operand();
                return self.after_operand(operand);
            }
        };
        self.next();
        let inner = Box::new(self.unary());
        First::Unary { operator, inner }.into()
    }

    fn operand(&mut self) -> Expr {
        let first = match self.kind() {
            Tok::Ident => {
                let ident = self.ident().unwrap_or_else(Ident::none);
                return First::Ident(ident).into();
            }
            Tok::Int => First::Int(match self.token_text(self.at) {
                // `010` is 8.
                text if text.len() > 1 && text.starts_with('0') => u64::MAX,
                text => text.parse().unwrap_or(u64::MAX),
            }),
            Tok::Float => First::Literal(Literal::Float),
            Tok::Imaginary => First::Literal(Literal::Imaginary),
            Tok::Char => First::Literal(Literal::Char),
            Tok::Text => First::Literal(Literal::Text),
            Tok::Bad => {
                self.mistakes += 1;
                First::Unknown
            }
            Tok::OpenParen => {
                let opening = self.at;
                let inner = self.inside(|parser| {
                    let inner = parser.expr();
                    match parser.kind() {
                        Tok::End => inner,
                        // `(a, b)` can become the arguments of something.
                        _ => parser.unknown(),
                    }
                });
                let operand = First::Paren(Box::new(inner)).into();
                return self.unsettled_without_end(operand, opening);
            }
            Tok::Func => {
                self.next();
                let mistakes = self.mistakes;
                let signature = self.signature();
                if self.kind() != Tok::OpenBrace {
                    return First::FunctionType(Box::new(signature)).into();
                }
                let mut body = None;
                // With a mistake in the signature, any name in the body can be a parameter.
                match self.is_brief || self.mistakes != mistakes {
                    true => self.skip_inside(),
                    false => body = Some(self.hidden(Self::block)),
                }
                return First::Function(Box::new(Function { signature, body })).into();
            }
            Tok::OpenBracket | Tok::Map | Tok::Chan | Tok::Struct | Tok::Interface => {
                return self.type_literal();
            }
            _ => return self.unknown(),
        };
        self.next();
        first.into()
    }

    /// Forgets what the value of an operand is, if the bracket that it ends with has no end. A
    /// selector can still follow.
    fn unsettled_without_end(&self, mut operand: Expr, opening: usize) -> Expr {
        if !self.has_end(opening) {
            operand.after.push(After::Unsettled(Ident::none()));
        }
        operand
    }

    /// Reads selectors, calls and the like after an operand.
    fn after_operand(&mut self, mut operand: Expr) -> Expr {
        loop {
            let opening = self.at + usize::from(self.kind() == Tok::Dot);
            let after = match self.kind() {
                Tok::Dot => match self.kind_at(1) {
                    Tok::Ident => {
                        self.next();
                        let name = self.ident().unwrap_or_else(Ident::none);
                        match self.unclosed {
                            Some(_) => After::Unsettled(name),
                            None => After::Selector(name),
                        }
                    }
                    Tok::OpenParen => {
                        self.next();
                        After::Assert(self.inside(|parser| match parser.eat(Tok::Type) {
                            true => None,
                            false => Some(parser.ty()),
                        }))
                    }
                    _ => {
                        // Somebody is writing the name right now.
                        self.mistakes += 1;
                        self.next();
                        After::Selector(Ident::none())
                    }
                },
                Tok::OpenBracket => self.index(),
                Tok::OpenParen => {
                    let mut arguments = Vec::new();
                    let mut is_spread = false;
                    self.inside(|parser| {
                        parser.separated(|parser| {
                            let argument = parser.expr();
                            arguments.push(parser.followed(argument, &[Tok::Ellipsis]));
                            is_spread = parser.eat(Tok::Ellipsis);
                        });
                    });
                    After::Call {
                        arguments,
                        is_spread,
                    }
                }
                Tok::OpenBrace if is_literal_type(&operand, self.allows_literals) => {
                    if self.unclosed == Some(Tok::OpenBracket) {
                        // The type can be what is before the bracket.
                        operand.after.push(After::Unsettled(Ident::none()));
                    }
                    After::Elements(self.elements())
                }
                _ => return operand,
            };
            let is_selector = matches!(after, After::Selector(_) | After::Unsettled(_));
            operand.after.push(after);
            if !is_selector {
                operand = self.unsettled_without_end(operand, opening);
            }
        }
    }

    fn index(&mut self) -> After {
        let mut is_slice = false;
        let mut all = Vec::new();
        let mistakes = self.mistakes;
        self.inside(|parser| {
            loop {
                parser.skip_lines();
                match parser.kind() {
                    Tok::End => break,
                    Tok::Colon => {
                        is_slice = true;
                        parser.next();
                    }
                    Tok::Comma => parser.next(),
                    _ => {
                        let start = parser.at;
                        let mut expr = parser.expr();
                        if parser.unclosed.is_some() && parser.kind() == Tok::Colon {
                            // It can also be the key in a literal around.
                            expr = First::Unknown.into();
                        }
                        all.push(parser.followed(expr, &[Tok::Colon]));
                        if parser.at == start {
                            parser.skip_one();
                        }
                    }
                }
            }
        });
        if self.mistakes != mistakes {
            // It can also be the start of a slice.
            all.push(First::Unknown.into());
            return After::Index(all);
        }
        match is_slice {
            true => After::Slice(all),
            false => After::Index(all),
        }
    }

    /// The elements of a literal between its braces.
    fn elements(&mut self) -> Vec<Element> {
        let mut elements = Vec::new();
        if self.is_brief {
            self.skip_inside();
            return elements;
        }
        self.hidden(|parser| {
            parser.inside(|parser| {
                parser.separated(|parser| {
                    let mut key = None;
                    let mut value = parser.element();
                    if parser.eat(Tok::Colon) {
                        parser.skip_lines();
                        key = Some(replace(&mut value, First::Unknown.into()));
                        // With another `:` the value is missing, and this is the next key.
                        value = parser.element();
                    }
                    value = parser.followed(value, &[]);
                    elements.push(Element { key, value });
                });
            });
        });
        elements
    }

    fn element(&mut self) -> Expr {
        match self.kind() == Tok::OpenBrace {
            true => First::Elements(self.deeper(Vec::new(), Self::elements)).into(),
            false => self.expr(),
        }
    }

    // Statements

    fn block(&mut self) -> Block {
        let around = take(&mut self.skipped);
        let block = self.block_with_skipped();
        self.skipped = around;
        block
    }

    /// Reads a block that gets the names that were left out before it.
    fn block_with_skipped(&mut self) -> Block {
        let mut stmts = Vec::new();
        if self.kind() == Tok::OpenBrace {
            let is_in_params = replace(&mut self.is_in_params, false);
            stmts = self.inside(|parser| {
                parser.unclosed = None;
                parser.deeper(Vec::new(), Self::stmts)
            });
            self.is_in_params = is_in_params;
        }
        let skipped = take(&mut self.skipped);
        Block { stmts, skipped }
    }

    /// Reads statements up to the end of the block or the next case.
    fn stmts(&mut self) -> Vec<Stmt> {
        let mut stmts = Vec::<Stmt>::new();
        // The first one in the line, and the first one after the last clause without `case`.
        let (mut line, mut clause) = (0, 0);
        loop {
            self.skip_lines();
            if matches!(self.kind(), Tok::End | Tok::Case | Tok::Default) {
                return stmts;
            }
            let (start, count) = (self.at, stmts.len());
            if self.tokens[start - 1].kind != Tok::Semicolon {
                line = count;
            }
            let mistakes = self.mistakes;
            let is_complete = self.stmt(&mut stmts);
            let is_end = |kind| matches!(kind, Tok::Newline | Tok::Case | Tok::Default);
            let is_over = matches!(self.kind(), Tok::End | Tok::Semicolon) || is_end(self.kind());
            let has_more = !is_complete && !is_over;
            let mut lost = Vec::new();
            if has_more && self.kind() == Tok::Colon {
                // This is a clause without `case`, so nothing before it is declared here.
                let before = &stmts[replace(&mut clause, count)..count];
                lost.extend(before.iter().flat_map(declared_names));
            } else if has_more || self.mistakes != mistakes {
                // `a := b; c {` can miss an `if`, and then `a` is only declared in the block.
                let before = &stmts[replace(&mut line, count)..count];
                lost.extend(before.iter().flat_map(declared_names));
            }
            if has_more {
                // With a mistake in the line, the names in it can mean anything.
                if let [last] = &mut stmts[count..]
                    && !last.has_block()
                {
                    *last = Stmt::Unclear(declared_names(last).collect());
                }
                self.skip_until(is_end);
            }
            if !lost.is_empty() {
                stmts.push(Stmt::Lost(lost));
            }
            if !self.unclear.is_empty() {
                stmts.push(Stmt::Unclear(take(&mut self.unclear)));
            }
            if self.at == start {
                self.skip_one();
            }
        }
    }

    /// Reads a statement, or only its label. Returns whether the end of the line was read too, or
    /// does not matter.
    fn stmt(&mut self, stmts: &mut Vec<Stmt>) -> bool {
        match self.kind() {
            Tok::Ident if self.kind_at(1) == Tok::Colon => {
                stmts.extend(self.ident().map(Stmt::Label));
                self.next();
                return true;
            }
            keyword @ (Tok::Const | Tok::Type | Tok::Var) => {
                self.group(|parser, iota| {
                    let decl = parser.spec(keyword, iota);
                    stmts.extend(decl.map(|decl| Stmt::Decl(Box::new(decl))));
                });
                return true;
            }
            Tok::OpenBrace => stmts.push(Stmt::Block(self.block())),
            Tok::If => stmts.push(self.if_stmt()),
            Tok::For => stmts.push(self.for_stmt()),
            Tok::Switch => stmts.push(self.switch_stmt()),
            Tok::Select => {
                self.next();
                stmts.push(Stmt::Select(self.clauses(true)));
            }
            Tok::Return => {
                self.next();
                if !is_line_end(self.kind()) && self.kind() != Tok::End {
                    stmts.push(Stmt::Return(self.expr_list()));
                }
            }
            Tok::Break | Tok::Continue | Tok::Goto => {
                self.next();
                stmts.extend(self.ident().map(Stmt::Jump));
            }
            Tok::Fallthrough => self.next(),
            Tok::Go | Tok::Defer => {
                self.next();
                stmts.push(Stmt::Expr(self.expr()));
            }
            _ => match self.simple_stmt() {
                // The `for` before it is missing.
                Some(stmt @ Stmt::Range(_)) => {
                    self.mistakes += 1;
                    self.unclear.extend(declared_names(&stmt));
                }
                // Nobody would write only a name, so there is more to come.
                Some(Stmt::Expr(name))
                    if name.as_ident().is_some() && self.tokens[self.at - 1].kind == Tok::Ident =>
                {
                    stmts.push(Stmt::Assign {
                        left: vec![name],
                        right: Vec::new(),
                    });
                }
                stmt => stmts.extend(stmt),
            },
        }
        false
    }

    fn starts_expr(&self) -> bool {
        self.starts_type()
            || matches!(
                self.kind(),
                Tok::Int
                    | Tok::Float
                    | Tok::Imaginary
                    | Tok::Char
                    | Tok::Text
                    | Tok::Plus
                    | Tok::Minus
                    | Tok::Caret
                    | Tok::Not
                    | Tok::Ampersand
            )
    }

    /// Reads an expression, assignment, definition or the like. A `range` clause is left with an
    /// empty body.
    fn simple_stmt(&mut self) -> Option<Stmt> {
        if !self.starts_expr() {
            return None;
        }
        let mut left = self.expr_list();
        let operator = self.kind();
        Some(match operator {
            Tok::Define | Tok::Assign => {
                self.next();
                let is_define = operator == Tok::Define;
                if self.kind() == Tok::Range {
                    return Some(self.range(left, is_define));
                }
                let right = self.expr_list();
                match is_define {
                    true => Stmt::Define { left, right },
                    false => Stmt::Assign { left, right },
                }
            }
            Tok::AssignOp => {
                self.next();
                let right = self.expr_list();
                Stmt::Assign { left, right }
            }
            Tok::Arrow => {
                self.next();
                let channel = left.swap_remove(0);
                let value = self.expr();
                Stmt::Send { channel, value }
            }
            _ => {
                self.eat(Tok::Step);
                match left.len() {
                    1 => Stmt::Expr(left.swap_remove(0)),
                    // This is an assignment that somebody has not finished.
                    _ => Stmt::Assign {
                        left,
                        right: Vec::new(),
                    },
                }
            }
        })
    }

    fn range(&mut self, left: Vec<Expr>, is_define: bool) -> Stmt {
        self.next();
        Stmt::Range(Box::new(Range {
            left,
            is_define,
            over: self.expr(),
            body: Block {
                stmts: Vec::new(),
                skipped: Vec::new(),
            },
        }))
    }

    /// Reads the statements in front of a block: `init; condition; post`, or only the condition. The
    /// end of a line could stand for a `;` too, but most likely somebody is still writing the line.
    fn header(&mut self) -> [Option<Stmt>; 3] {
        self.allows_literals = false;
        let mut condition = match self.kind() {
            Tok::Range => Some(self.range(Vec::new(), false)),
            _ => self.simple_stmt(),
        };
        let (mut init, mut post) = (None, None);
        if self.eat(Tok::Semicolon) {
            init = condition;
            condition = self.simple_stmt();
            self.eat(Tok::Semicolon);
            post = self.simple_stmt();
        }
        self.allows_literals = true;
        let all = [init, condition, post];
        let end = self.at;
        self.skip_until(|kind| matches!(kind, Tok::OpenBrace | Tok::Newline));
        let has_block = self.kind() == Tok::OpenBrace;
        if has_block && self.at == end {
            return all;
        }
        // It is not finished. Without a block, nobody knows how far its names reach.
        let names = all.iter().flatten().flat_map(declared_names);
        let names = names.collect::<Vec<_>>();
        if !has_block {
            self.unclear.extend(&names);
        }
        [Some(Stmt::Unclear(names)), None, None]
    }

    fn if_stmt(&mut self) -> Stmt {
        // Nearly all have one, and an arm is large.
        let mut arms = Vec::with_capacity(1);
        let mut other = None;
        loop {
            self.next();
            let [init, condition, _] = self.header();
            arms.push(Arm {
                init,
                condition,
                then: self.block(),
            });
            if !self.eat(Tok::Else) {
                break;
            }
            if self.kind() != Tok::If {
                other = Some(self.block());
                break;
            }
        }
        Stmt::If(Box::new(If { arms, other }))
    }

    fn for_stmt(&mut self) -> Stmt {
        self.next();
        let [init, condition, post] = self.header();
        let body = self.block();
        match condition {
            Some(Stmt::Range(mut range)) => {
                range.body = body;
                Stmt::Range(range)
            }
            condition => Stmt::For(Box::new(For {
                init,
                condition,
                post,
                body,
            })),
        }
    }

    fn switch_stmt(&mut self) -> Stmt {
        self.next();
        let [init, tag, _] = self.header();
        let clauses = self.clauses(false);
        let is_guard = |value: &Expr| matches!(value.after[..], [.., After::Assert(None)]);
        let (bound, mut value) = match tag {
            Some(Stmt::Expr(value)) if is_guard(&value) => (None, value),
            // `=` is a mistake for `:=` there.
            Some(Stmt::Define { left, mut right } | Stmt::Assign { left, mut right })
                if matches!(&right[..], [value] if is_guard(value)) && left.len() == 1 =>
            {
                (left[0].as_ident(), right.swap_remove(0))
            }
            mut tag => {
                // Only a type switch can declare a name there, and this one is not finished.
                if let Some(stmt @ (Stmt::Define { .. } | Stmt::Assign { .. })) = &mut tag {
                    *stmt = Stmt::Unclear(declared_names(stmt).collect());
                }
                return Stmt::Switch(Box::new(Switch { init, tag, clauses }));
            }
        };
        value.after.pop();
        Stmt::TypeSwitch(Box::new(TypeSwitch {
            init,
            bound,
            value,
            clauses,
        }))
    }

    fn clauses(&mut self, is_select: bool) -> Vec<Clause> {
        let mut clauses = Vec::new();
        if self.kind() == Tok::OpenBrace {
            self.inside(|parser| {
                parser.unclosed = None;
                parser.deeper((), |parser| {
                    while parser.kind() != Tok::End {
                        match parser.kind() {
                            Tok::Case | Tok::Default => clauses.push(parser.clause(is_select)),
                            _ => parser.skip_one(),
                        }
                    }
                });
            });
        }
        clauses
    }

    /// Whether a `:` comes before the end of the line.
    fn has_colon(&self) -> bool {
        let mut at = self.at;
        while at < self.limit {
            let token = self.tokens[at];
            match token.kind {
                Tok::Colon => return true,
                Tok::Case | Tok::Default | Tok::Newline => return false,
                Tok::OpenParen | Tok::OpenBracket | Tok::OpenBrace => at = self.after_bracket(at),
                _ => at += 1,
            }
        }
        false
    }

    fn clause(&mut self, is_select: bool) -> Clause {
        let is_default = self.kind() == Tok::Default;
        self.next();
        let around = take(&mut self.skipped);
        let (mut values, mut communication) = (Vec::new(), None);
        match (is_default, is_select) {
            (true, _) => {}
            // What follows can also be the first statement.
            _ if !self.has_colon() => {}
            (_, true) => communication = self.simple_stmt(),
            (_, false) => values = self.expr_list(),
        }
        self.skip_until(|kind| {
            matches!(kind, Tok::Colon | Tok::Case | Tok::Default | Tok::Newline)
        });
        self.eat(Tok::Colon);
        let stmts = self.stmts();
        let skipped = replace(&mut self.skipped, around);
        Clause {
            values,
            communication,
            body: Block { stmts, skipped },
        }
    }
}
