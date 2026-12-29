//! Reads Kotlin files.
//!
//! The Tree-sitter grammar for Kotlin loses parts of real files: 71 of the 946 in okhttp and okio,
//! for example every `fun interface`. A lost declaration sends names to another one with the same
//! name, so this follows the grammar in the Kotlin specification itself.

use std::cell::Cell;

use frigg_scip::{Budget, Name};

use crate::ast::{
    AnonymousFunction, Argument, Ast, Body, Call, Catch, Class, ClassIndex, ClassKind, Condition,
    Construct, Constructed, Entry, Expr, ExprId, Flags, ForEach, Ident, If, Invoke, Lambda,
    Language, Literal, Member, MemberIndex, MemberKind, Operator, Owner, Parameter, Pattern,
    Primitive, Setter, Span, Super, Try, TypeId, TypeParameter, TypePart, TypePath, TypeRef,
    Variable, When, Word,
};
use crate::builder::{Breaks, Builder};
use crate::java;
use crate::lexer::{Lexeme, Token, has_whole_blocks, lex};

/// How many tokens a type can have where it only may be one: `a < b` starts like `a<b>()`. A file
/// with a longer one is not read.
const MAX_LOOK_AHEAD: usize = 400;
/// The same for how deep it is nested.
const MAX_TYPE_DEPTH: u32 = 40;

/// Keywords that never are names.
const KEYWORDS: &[&str] = &[
    "as",
    "break",
    "class",
    "continue",
    "do",
    "else",
    "false",
    "for",
    "fun",
    "if",
    "in",
    "interface",
    "is",
    "null",
    "object",
    "package",
    "return",
    "super",
    "this",
    "throw",
    "true",
    "try",
    "typealias",
    "val",
    "var",
    "when",
    "while",
];

const MODIFIERS: &[&str] = &[
    "abstract",
    "actual",
    "annotation",
    "companion",
    "const",
    "crossinline",
    "data",
    "enum",
    "expect",
    "external",
    "final",
    "infix",
    "inline",
    "inner",
    "internal",
    "lateinit",
    "noinline",
    "open",
    "operator",
    "override",
    "private",
    "protected",
    "public",
    "sealed",
    "suspend",
    "tailrec",
    "value",
    "vararg",
];

/// Reads a file. `file_name` is the last part of its path.
pub(crate) fn read(text: &str, file_name: &str, budget: &Budget) -> Ast {
    let tokens = lex(text);
    let mut reader = Reader {
        b: Builder::new(Language::Kotlin, budget),
        text,
        ends: ends(text, &tokens),
        after: vec![0; tokens.len()],
        tokens,
        at: 0,
        no_lambda: false,
        ignores_lines: false,
        assigned: 0,
        breaks: Breaks::default(),
        label: None,
        is_static: false,
        is_too_long: Cell::new(false),
    };
    // With another number of brackets, declarations can seem to be anywhere.
    if has_whole_blocks(text, &reader.tokens) {
        reader.file(file_name);
        reader.b.ast.is_cut |= reader.is_too_long.get();
        if file_name.ends_with(".kts") {
            reader.hide_top();
        }
    } else {
        reader.b.ast.is_cut = true;
    }
    reader.b.ast
}

impl Reader<'_> {
    /// What a script declares belongs to its run, and no other file can use it.
    fn hide_top(&mut self) {
        let facts = &mut self.b.ast.facts;
        for class in facts
            .classes
            .iter_mut()
            .filter(|class| class.owner == Owner::File)
        {
            class.flags.add(Flags::PRIVATE);
            if class.kind == ClassKind::File {
                for member in &class.members {
                    facts.members[member.at()].flags.add(Flags::PRIVATE);
                }
            }
        }
    }
}

/// For every `(` and `[` the position after the bracket that closes it, if no block is inside.
fn ends(text: &str, tokens: &[Lexeme]) -> Vec<u32> {
    let mut ends = vec![0; tokens.len()];
    let mut open = Vec::new();
    for (at, lexeme) in tokens.iter().enumerate() {
        if lexeme.token != Token::Sign {
            continue;
        }
        match text.as_bytes().get(lexeme.start as usize) {
            Some(b'(' | b'[') => open.push(at),
            Some(b')' | b']') => {
                if let Some(start) = open.pop() {
                    ends[start] = at as u32 + 1;
                }
            }
            Some(b'{' | b'}') => open.clear(),
            _ => {}
        }
    }
    ends
}

/// The class in which Java finds what is at the top of a file.
pub(crate) fn file_class(file_name: &str) -> String {
    let stem = file_name.split('.').next().unwrap_or(file_name);
    let mut chars = stem.chars();
    let first = chars.next().map(|first| first.to_uppercase().to_string());
    format!("{}{}Kt", first.unwrap_or_default(), chars.as_str())
}

/// What Java can call the getter and the setter of a property.
pub(crate) fn accessor_names(property: &str) -> Vec<Name> {
    java_names(&Modifiers::default(), property, true)
}

struct Reader<'s> {
    b: Builder<'s>,
    text: &'s str,
    tokens: Vec<Lexeme>,
    at: usize,
    /// Whether `{` starts the body of a class instead of a lambda, as after `by value`.
    no_lambda: bool,
    /// Whether this is in parentheses, where line breaks end nothing.
    ignores_lines: bool,
    /// How many assignments there were.
    assigned: usize,
    breaks: Breaks<'s>,
    /// That of the loop that starts here.
    label: Option<&'s str>,
    /// Whether the next declaration is in `companion { .. }`.
    is_static: bool,
    /// See [`ends`].
    ends: Vec<u32>,
    /// Where the modifiers and annotations end that start at a token, or 0 if nobody looked. A
    /// long row of them would be looked at again for each one.
    after: Vec<u32>,
    /// Whether something was longer than looking ahead goes.
    is_too_long: Cell<bool>,
}

/// What modifiers and annotations say about a declaration.
#[derive(Debug, Default)]
struct Modifiers<'s> {
    flags: Flags,
    is_enum: bool,
    is_annotation: bool,
    is_companion: bool,
    is_inner: bool,
    /// The argument of `JvmName`, and those for the getter and setter.
    jvm_names: [Option<&'s str>; 3],
    contexts: Vec<Parameter>,
}

/// An expression that can still turn out to be a call.
enum Link {
    Expr(ExprId),
    Name(Ident),
    /// The last part says whether it is behind `?.`.
    Field(ExprId, Ident, bool),
}

/// Whether a word is a keyword or a modifier.
pub(crate) fn is_reserved(word: &str) -> bool {
    is_keyword(word) || MODIFIERS.binary_search(&word).is_ok()
}

fn is_keyword(word: &str) -> bool {
    KEYWORDS.binary_search(&word).is_ok()
}

impl<'s> Reader<'s> {
    // Tokens.

    fn peek(&self, ahead: usize) -> Lexeme {
        let last = self.tokens.len() - 1;
        // Every token can look at many others. Without a budget the text seems to end.
        let is_spent = match ahead {
            0 => self.b.budget.is_spent(),
            _ => !self.b.budget.spend(1),
        };
        let at = if is_spent { last } else { self.at + ahead };
        let mut lexeme = self.tokens[at.min(last)];
        lexeme.is_first &= !self.ignores_lines;
        lexeme
    }

    fn text_of(&self, lexeme: Lexeme) -> &'s str {
        self.text
            .get(lexeme.start as usize..lexeme.end as usize)
            .unwrap_or("")
    }

    fn is_end(&self) -> bool {
        self.peek(0).token == Token::End
    }

    /// Whether the token there is this sign or word.
    fn is_at(&self, ahead: usize, text: &str) -> bool {
        let lexeme = self.peek(ahead);
        matches!(lexeme.token, Token::Sign | Token::Word) && self.text_of(lexeme) == text
    }

    fn at(&self, text: &str) -> bool {
        self.is_at(0, text)
    }

    fn at_any(&self, texts: &[&str]) -> bool {
        let lexeme = self.peek(0);
        matches!(lexeme.token, Token::Sign | Token::Word) && texts.contains(&self.text_of(lexeme))
    }

    fn is_first(&self) -> bool {
        self.peek(0).is_first
    }

    fn bump(&mut self) -> Lexeme {
        let lexeme = self.peek(0);
        if self.at + 1 < self.tokens.len() {
            self.at += 1;
        }
        lexeme
    }

    fn eat(&mut self, text: &str) -> bool {
        let is_there = self.at(text);
        if is_there {
            self.bump();
        }
        is_there
    }

    fn is_name_at(&self, ahead: usize) -> bool {
        let lexeme = self.peek(ahead);
        match lexeme.token {
            Token::Quoted => true,
            Token::Word => !is_keyword(self.text_of(lexeme)),
            _ => false,
        }
    }

    fn name(&mut self) -> Option<Ident> {
        if !self.is_name_at(0) {
            return None;
        }
        let lexeme = self.bump();
        Some(self.ident(lexeme))
    }

    /// The name of a declaration.
    fn word(&self, ident: Ident) -> Word {
        let range = ident.span.start as usize..ident.span.end as usize;
        let text = self.text.get(range).unwrap_or_default();
        Word::new(text.trim_matches('`'), ident.span)
    }

    fn ident(&mut self, lexeme: Lexeme) -> Ident {
        let text = self.text_of(lexeme).trim_matches('`');
        self.b.ident(text, lexeme.span())
    }

    /// Whether nothing is between the last token and this one.
    fn is_glued(&self, ahead: usize) -> bool {
        let at = self.at + ahead;
        at > 0 && self.peek(ahead).start == self.tokens[(at - 1).min(self.tokens.len() - 1)].end
    }

    fn is_open(&self) -> bool {
        self.at_any(&["(", "[", "{"]) || self.peek(0).token == Token::CodeStart
    }

    fn is_close(&self) -> bool {
        self.at_any(&[")", "]", "}"]) || matches!(self.peek(0).token, Token::CodeEnd | Token::End)
    }

    /// Leaves out a token, or a pair of brackets with everything in it.
    fn skip_one(&mut self) {
        self.b.broken();
        let mut open = 0u32;
        loop {
            if self.is_open() {
                open += 1;
            } else if self.is_close() {
                if self.is_end() {
                    break;
                }
                open = open.saturating_sub(1);
            }
            self.bump();
            if open == 0 {
                break;
            }
        }
    }

    /// Takes a sign that has to be there.
    fn expect(&mut self, text: &str) -> bool {
        let is_there = self.eat(text);
        if !is_there {
            self.b.broken();
        }
        is_there
    }

    /// Goes to the end of a list or block. What is before it could not be read.
    fn close(&mut self, end: &str) {
        while !self.at(end) {
            // A missing bracket must not take the rest of the file with it.
            let is_over = matches!(self.peek(0).token, Token::CodeEnd | Token::End);
            if is_over || self.at("}") || end != "}" && self.is_close() {
                return self.b.broken();
            }
            self.skip_one();
        }
        self.bump();
    }

    /// Goes one level deeper, or leaves out what is there.
    fn deeper<T: Default>(&mut self, read: impl FnOnce(&mut Self) -> T) -> T {
        let budget = self.b.budget;
        if let Some(value) = budget.deeper(|| read(self)) {
            return value;
        }
        self.b.ast.is_cut = true;
        while !self.is_close() && !self.at_any(&[",", ";"]) {
            self.skip_one();
        }
        T::default()
    }

    fn placed<T>(&mut self, is_fact: bool, read: impl FnOnce(&mut Self) -> T) -> T {
        let before = std::mem::replace(&mut self.b.is_fact, is_fact);
        let value = read(self);
        self.b.is_fact = before;
        value
    }

    /// Reads something in parentheses, or something that ends with its line.
    fn within<T>(&mut self, ignores_lines: bool, read: impl FnOnce(&mut Self) -> T) -> T {
        let no_lambda = std::mem::replace(&mut self.no_lambda, false);
        let before = std::mem::replace(&mut self.ignores_lines, ignores_lines);
        let value = read(self);
        self.no_lambda = no_lambda;
        self.ignores_lines = before;
        value
    }

    fn in_parentheses<T>(&mut self, read: impl FnOnce(&mut Self) -> T) -> T {
        self.within(true, read)
    }

    fn in_lines<T>(&mut self, read: impl FnOnce(&mut Self) -> T) -> T {
        self.within(false, read)
    }

    /// Stands for an expression that the code can leave out.
    fn nothing(&mut self) -> ExprId {
        self.b.expr(Expr::Missing)
    }

    /// Stands for an expression that has to be there.
    fn missing(&mut self) -> ExprId {
        self.b.broken();
        self.nothing()
    }

    // Looking ahead. These return the position after what they look for.

    /// Whether the end of looking ahead is reached. Then nobody knows what is there.
    fn is_far(&self, at: usize) -> bool {
        let is_far = at >= MAX_LOOK_AHEAD;
        self.is_too_long.set(self.is_too_long.get() || is_far);
        is_far
    }

    fn scan_type(&self, at: usize, depth: u32) -> Option<usize> {
        if depth > MAX_TYPE_DEPTH {
            self.is_too_long.set(true);
            return None;
        }
        let mut at = at;
        while self.is_at(at, "@") {
            if self.is_far(at) {
                return None;
            }
            at = self.scan_annotation(at, depth + 1)?;
        }
        loop {
            if self.is_at(at, "suspend") && !self.is_at(at + 1, ".") {
                at += 1;
            } else if self.is_at(at, "context") && self.is_at(at + 1, "(") {
                at = self.scan_brackets(at + 1)?;
            } else {
                break;
            }
            if self.is_far(at) {
                return None;
            }
        }
        // Only what is in parentheses can be the parameters of a function.
        let mut is_list = self.is_at(at, "(");
        if is_list {
            at = self.scan_brackets(at)?;
        } else {
            loop {
                if !self.is_name_at(at) || self.is_far(at) {
                    return None;
                }
                at += 1;
                if self.is_at(at, "<") {
                    at = self.scan_type_arguments(at, depth + 1)?;
                }
                if self.is_at(at, ".") && self.is_name_at(at + 1) {
                    at += 1;
                } else {
                    break;
                }
            }
        }
        loop {
            if self.is_far(at) {
                return None;
            }
            if self.is_at(at, "?") {
                at += 1;
            } else if self.is_at(at, "!!") {
                return None;
            } else if is_list && self.is_at(at, "->") || self.is_at(at, "&") {
                return self.scan_type(at + 1, depth + 1);
            } else if (self.is_at(at, ".") || self.is_at(at, "?.")) && self.is_at(at + 1, "(") {
                at = self.scan_brackets(at + 1)?;
                is_list = true;
            } else {
                return Some(at);
            }
        }
    }

    fn scan_brackets(&self, at: usize) -> Option<usize> {
        let end = self
            .ends
            .get(self.at + at)
            .copied()
            .filter(|end| *end > 0)?;
        Some(end as usize - self.at)
    }

    fn scan_type_arguments(&self, at: usize, depth: u32) -> Option<usize> {
        let mut at = at + 1;
        loop {
            if self.is_far(at) {
                return None;
            }
            if self.is_at(at, ">") {
                return Some(at + 1);
            }
            if self.is_at(at, "*") {
                at += 1;
            } else {
                if self.is_at(at, "in") || self.is_at(at, "out") && self.is_name_at(at + 1) {
                    at += 1;
                }
                at = self.scan_type(at, depth)?;
            }
            if self.is_at(at, ",") {
                at += 1;
            } else if !self.is_at(at, ">") {
                return None;
            }
        }
    }

    fn scan_annotation(&self, at: usize, depth: u32) -> Option<usize> {
        let start = at;
        let mut at = at + 1;
        if self.is_at(at, "[") {
            return self.scan_brackets(at);
        }
        if self.is_name_at(at) && self.is_at(at + 1, ":") {
            at += 2;
            if self.is_at(at, "[") {
                return self.scan_brackets(at);
            }
        }
        loop {
            if !self.is_name_at(at) || at >= start + MAX_LOOK_AHEAD {
                return None;
            }
            at += 1;
            if !self.is_at(at, ".") {
                break;
            }
            at += 1;
        }
        if self.is_at(at, "<") {
            at = self.scan_type_arguments(at, depth)?;
        }
        // In front of a type, what follows after a space belongs to the type.
        if self.is_at(at, "(") && (depth == 0 || self.is_glued(at)) {
            at = self.scan_brackets(at)?;
        }
        Some(at)
    }

    /// Whether a modifier is there. These words are names if nothing follows that they can belong
    /// to, as in `(data: Buffer)`.
    fn is_modifier(&self, at: usize) -> bool {
        let lexeme = self.peek(at);
        lexeme.token == Token::Word
            && MODIFIERS.binary_search(&self.text_of(lexeme)).is_ok()
            && (matches!(self.peek(at + 1).token, Token::Word | Token::Quoted)
                || self.is_at(at + 1, "@"))
    }

    /// Finds the word after modifiers and annotations.
    fn after_modifiers(&mut self) -> usize {
        let mut at = 0;
        let mut starts = Vec::new();
        let end = loop {
            let known = self.after.get(self.at + at).copied().unwrap_or(0);
            if known > 0 {
                break known as usize - self.at;
            }
            let end = if self.is_at(at, "@") {
                self.scan_annotation(at, 0)
            } else if self.is_at(at, "context") && self.is_at(at + 1, "(") {
                self.scan_brackets(at + 1)
            } else {
                self.is_modifier(at).then_some(at + 1)
            };
            let Some(end) = end else {
                break at;
            };
            starts.push(self.at + at);
            at = end;
        };
        for start in starts {
            self.after[start] = (self.at + end) as u32;
        }
        end
    }

    /// Whether a declaration starts here. Modifiers are names in other places.
    fn is_declaration(&mut self, is_member: bool) -> bool {
        let at = self.after_modifiers();
        let lexeme = self.peek(at);
        if lexeme.token != Token::Word {
            return false;
        }
        match self.text_of(lexeme) {
            "class" | "interface" | "typealias" | "val" | "var" => true,
            "object" => is_member || self.is_name_at(at + 1),
            "fun" => is_member || self.is_named_function(at),
            "constructor" => is_member && self.is_at(at + 1, "("),
            "init" => is_member && self.is_at(at + 1, "{"),
            _ => false,
        }
    }

    /// Tells `fun T.name()` from `fun T.()`.
    fn is_named_function(&self, at: usize) -> bool {
        let mut at = at + 1;
        if self.is_at(at, "interface") {
            return true;
        }
        if self.is_at(at, "<") {
            return true;
        }
        while self.is_at(at, "@") {
            match self.scan_annotation(at, 1) {
                Some(end) if !self.is_far(end) => at = end,
                _ => return false,
            }
        }
        if self.is_at(at, "(") {
            // The parameters, or a receiver in parentheses.
            return match self.scan_brackets(at) {
                Some(end) => {
                    (self.is_at(end, ".") || self.is_at(end, "?.")) && self.is_name_at(end + 1)
                }
                None => false,
            };
        }
        loop {
            if !self.is_name_at(at) || self.is_far(at) {
                return false;
            }
            at += 1;
            if self.is_at(at, "<") {
                match self.scan_type_arguments(at, 0) {
                    Some(end) => at = end,
                    None => return true,
                }
            }
            if self.is_at(at, "?") {
                at += 1;
            }
            if self.is_at(at, ".") || self.is_at(at, "?.") {
                at += 1;
            } else {
                return true;
            }
        }
    }

    /// Whether `{` is followed by a list of parameters and `->`.
    fn has_lambda_parameters(&self, start: usize) -> bool {
        let mut at = start;
        loop {
            if self.is_at(at, "->") {
                return true;
            }
            if self.is_far(at) {
                return false;
            }
            if self.is_at(at, "(") || self.is_at(at, "[") {
                match self.scan_brackets(at) {
                    Some(end) => at = end,
                    None => return false,
                }
            } else if self.is_name_at(at) {
                at += 1;
            } else {
                return false;
            }
            if self.is_at(at, ":") {
                // The type of a parameter can have an arrow of its own.
                match self.scan_type(at + 1, 0) {
                    Some(end) => at = end,
                    None => return false,
                }
            }
            if self.is_at(at, ",") {
                at += 1;
            } else if !self.is_at(at, "->") {
                return false;
            }
        }
    }

    // Files.

    fn file(&mut self, file_name: &str) {
        let mut class_name = file_class(file_name);
        let is_script = file_name.ends_with(".kts");
        while self.at("@") && self.is_at(1, "file") {
            self.annotation(&mut Modifiers::default(), Some(&mut class_name), true);
        }
        if self.eat("package") {
            let mut path = Vec::new();
            while let Some(name) = self.name() {
                path.push(self.word(name));
                if !self.eat(".") {
                    break;
                }
            }
            self.b.check_path(path.len());
            self.b.ast.facts.package = path;
        }
        self.eat(";");
        while self.eat("import") {
            self.import();
        }
        let class = Class {
            name: Word::new(&class_name, Span::NONE),
            kind: ClassKind::File,
            flags: Flags::STATIC,
            ..Class::default()
        };
        let index = self.b.class(class);
        let mut loose = Vec::new();
        let mut code = None;
        while !self.is_end() {
            if self.eat(";") {
                continue;
            }
            let word = self.after_modifiers();
            let is_class = ["class", "interface", "object"]
                .iter()
                .any(|class| self.is_at(word, class))
                || self.is_at(word, "fun") && self.is_at(word + 1, "interface");
            if self.is_declaration(!is_script) {
                if is_class {
                    self.declaration();
                } else {
                    let around = self.b.enter(Owner::Class(index));
                    self.declaration();
                    self.b.leave(around);
                }
            } else if is_script {
                // All statements of a script are one piece of code.
                let around = self.b.enter(Owner::Class(index));
                let member = *code.get_or_insert_with(|| {
                    self.b.member(Member {
                        kind: MemberKind::Initializer,
                        ..Member::default()
                    })
                });
                let inside = self.b.enter(Owner::Member(member));
                loose.extend(self.statement());
                self.b.leave(inside);
                self.b.leave(around);
            } else {
                self.skip_one();
            }
        }
        if let Some(member) = code {
            let root = self.b.expr(Expr::Block(loose.into()));
            self.b.member_mut(member).body = Some(Body {
                is_fact: false,
                root,
            });
        }
    }

    fn import(&mut self) {
        let mut path = Vec::new();
        let mut is_star = false;
        loop {
            if self.eat("*") {
                is_star = true;
                break;
            }
            // Packages can have the names of keywords.
            let lexeme = self.peek(0);
            if !matches!(lexeme.token, Token::Word | Token::Quoted) {
                break;
            }
            self.bump();
            path.push(self.ident(lexeme));
            if !self.eat(".") {
                break;
            }
        }
        let alias = match self.eat("as") {
            true => self.name(),
            false => None,
        };
        self.eat(";");
        self.b.check_path(path.len());
        self.b.import(&path, alias, is_star, false, self.text);
    }

    // Modifiers and annotations.

    fn modifiers(&mut self) -> Modifiers<'s> {
        let mut modifiers = Modifiers::default();
        let mut has_access = false;
        if std::mem::take(&mut self.is_static) {
            modifiers.flags.add(Flags::STATIC);
        }
        loop {
            if self.at("@") {
                self.annotation(&mut modifiers, None, true);
                continue;
            }
            if self.at("context") && self.is_at(1, "(") {
                self.bump();
                modifiers.contexts = self.deeper(|reader| reader.values(true));
                continue;
            }
            if !self.is_modifier(0) {
                return modifiers;
            }
            let lexeme = self.bump();
            let word = self.text_of(lexeme);
            if matches!(word, "public" | "protected" | "private" | "internal")
                && std::mem::replace(&mut has_access, true)
            {
                // The first one belongs to something that is not there yet.
                self.b.broken();
            }
            let flag = match word {
                "abstract" => Flags::ABSTRACT,
                "actual" => Flags::ACTUAL,
                "annotation" => {
                    modifiers.is_annotation = true;
                    continue;
                }
                "companion" => {
                    modifiers.is_companion = true;
                    Flags::COMPANION
                }
                "data" => Flags::DATA,
                "enum" => {
                    modifiers.is_enum = true;
                    continue;
                }
                "expect" => Flags::EXPECT,
                "final" => Flags::FINAL,
                "infix" => Flags::INFIX,
                "inner" => {
                    modifiers.is_inner = true;
                    continue;
                }
                "open" | "sealed" => Flags::OPEN,
                "operator" => Flags::OPERATOR,
                "override" => Flags::OVERRIDE,
                "private" => Flags::PRIVATE,
                "protected" => Flags::PROTECTED,
                "public" => Flags::PUBLIC,
                "const" => Flags::JVM_FIELD,
                "lateinit" => Flags::JVM_FIELD,
                "vararg" => Flags::VARARGS,
                _ => continue,
            };
            modifiers.flags.add(flag);
        }
    }

    /// Reads annotations of which nothing but their names matters.
    fn annotations(&mut self) {
        while self.at("@") {
            self.annotation(&mut Modifiers::default(), None, false);
        }
    }

    /// `@Name(..)`, `@get:Name` or `@[A B]`. `has_space` says whether arguments can follow after a space.
    fn annotation(
        &mut self,
        modifiers: &mut Modifiers<'s>,
        file_class: Option<&mut String>,
        has_space: bool,
    ) {
        self.bump();
        self.deeper(|reader| reader.annotation_inside(modifiers, file_class, has_space));
    }

    fn annotation_inside(
        &mut self,
        modifiers: &mut Modifiers<'s>,
        file_class: Option<&mut String>,
        has_space: bool,
    ) {
        let mut target = "";
        if self.is_name_at(0) && self.is_at(1, ":") {
            let lexeme = self.bump();
            target = self.text_of(lexeme);
            self.bump();
        }
        let is_list = self.eat("[");
        let owner = self.b.owner;
        let mut file_class = file_class;
        while self.is_name_at(0) {
            let start = self.at;
            let ty = self.placed(false, Self::user_type);
            let name = self.text_of(self.tokens[(self.at - 1).max(start)]);
            let mut arguments = Box::default();
            if self.at("(") && (has_space || self.is_glued(0)) {
                let first = self.peek(1);
                if name == "JvmName" && first.token == Token::Text {
                    let value = self.text_of(first).trim_matches('"');
                    if let Some(file_class) = &mut file_class {
                        **file_class = value.to_owned();
                    }
                    let place = match target {
                        "get" => 1,
                        "set" => 2,
                        _ => 0,
                    };
                    modifiers.jvm_names[place] = Some(value);
                }
                let start = self.at;
                arguments = self.placed(false, Self::arguments);
                let mut tokens = self.tokens[start..self.at].iter();
                if name == "Deprecated"
                    && tokens.any(|lexeme| {
                        lexeme.token == Token::Word && self.text_of(*lexeme) == "HIDDEN"
                    })
                {
                    modifiers.flags.add(Flags::HIDDEN);
                }
            }
            match name {
                "JvmStatic" => modifiers.flags.add(Flags::JVM_STATIC),
                "JvmField" => modifiers.flags.add(Flags::JVM_FIELD),
                "LowPriorityInOverloadResolution" => modifiers.flags.add(Flags::LAST),
                _ => {}
            }
            self.b.annotation(owner, ty, arguments);
            if !is_list {
                break;
            }
        }
        if is_list {
            self.close("]");
        }
    }

    // Types.

    fn ty(&mut self) -> TypeId {
        let ty = self.deeper(Self::type_ref);
        self.b.ty(ty)
    }

    fn user_type(&mut self) -> TypeId {
        let path = self.type_path();
        self.b.ty(TypeRef::Named(path.into()))
    }

    /// `a.b.Outer<A>.Inner<B>`. Stops in front of what cannot belong to it.
    fn type_path(&mut self) -> Vec<TypePart> {
        let mut path = Vec::new();
        while let Some(name) = self.name() {
            let arguments = match self.at("<") {
                true => self.type_arguments(),
                false => Box::default(),
            };
            path.push(TypePart { name, arguments });
            if !(self.at(".") && self.is_name_at(1)) {
                break;
            }
            self.bump();
        }
        self.b.check_path(path.len());
        path
    }

    fn type_arguments(&mut self) -> Box<[TypeId]> {
        let mut types = Vec::new();
        self.bump();
        while !self.at(">") && !self.is_close() {
            let before = self.at;
            self.annotations();
            let ty = if self.eat("*") {
                self.b.ty(TypeRef::Any)
            } else if self.eat("in") {
                let ty = self.ty();
                self.b.ty(TypeRef::In(ty))
            } else if self.at("out") && !self.is_at(1, ",") && !self.is_at(1, ">") {
                self.bump();
                let ty = self.ty();
                self.b.ty(TypeRef::Out(ty))
            } else {
                self.ty()
            };
            types.push(ty);
            if !self.eat(",") {
                break;
            }
            if self.at == before {
                break;
            }
        }
        self.expect(">");
        types.into()
    }

    fn type_ref(&mut self) -> TypeRef {
        self.annotations();
        let mut contexts = Box::default();
        // They can be in any order.
        loop {
            if self.at("context") && self.is_at(1, "(") {
                self.bump();
                contexts = self.type_list().into();
            } else if self.at("suspend") && !self.is_at(1, ".") {
                self.bump();
            } else {
                break;
            }
        }
        let mut found = if self.at("(") {
            let types = self.type_list();
            if self.eat("->") {
                let result = self.ty();
                return TypeRef::Function {
                    has_receiver: false,
                    contexts,
                    parameters: types.into(),
                    result,
                };
            }
            match types.pop_only() {
                Some(only) => self.taken(only),
                None => TypeRef::Unknown,
            }
        } else {
            let path = self.type_path();
            if path.is_empty() {
                self.b.broken();
                return TypeRef::Unknown;
            }
            TypeRef::Named(path.into())
        };
        loop {
            if self.at("?") {
                self.bump();
                if !matches!(found, TypeRef::Nullable(_)) {
                    found = TypeRef::Nullable(self.b.ty(found));
                }
            } else if (self.at(".") || self.at("?.")) && self.is_at(1, "(") {
                self.bump();
                let receiver = self.b.ty(found);
                let mut parameters = vec![receiver];
                parameters.extend(self.type_list());
                self.eat("->");
                let result = self.ty();
                return TypeRef::Function {
                    has_receiver: true,
                    contexts,
                    parameters: parameters.into(),
                    result,
                };
            } else if self.at("&") && self.is_name_at(1) {
                self.bump();
                let first = self.b.ty(found);
                let second = self.ty();
                found = TypeRef::All(Box::new([first, second]));
            } else {
                return found;
            }
        }
    }

    /// Takes back the type that was added last.
    fn taken(&mut self, ty: TypeId) -> TypeRef {
        let code = self.b.code();
        match code.types.len() == ty.at() + 1 {
            true => code.types.pop().unwrap_or_default(),
            false => std::mem::take(&mut code.types[ty.at()]),
        }
    }

    /// The types in parentheses. Parameters of functions can have names.
    fn type_list(&mut self) -> TypeList {
        let mut types = Vec::new();
        self.bump();
        while !self.is_close() {
            let before = self.at;
            if self.is_name_at(0) && self.is_at(1, ":") {
                self.bump();
                self.bump();
            }
            types.push(self.ty());
            if !self.eat(",") || self.at == before {
                break;
            }
        }
        self.close(")");
        TypeList(types)
    }

    fn type_parameters(&mut self) -> Vec<TypeParameter> {
        let mut parameters = Vec::new();
        if !self.eat("<") {
            return parameters;
        }
        while !self.at(">") && !self.is_close() {
            self.annotations();
            let (mut is_in, mut is_out) = (false, false);
            while self.at_any(&["in", "out", "reified"]) && !self.is_at(1, ",") {
                is_in |= self.at("in");
                is_out |= self.at("out");
                self.bump();
            }
            let Some(name) = self.name() else {
                break;
            };
            let bounds = match self.eat(":") {
                true => Box::new([self.ty()]) as Box<[_]>,
                false => Box::default(),
            };
            let name = self.word(name);
            parameters.push(TypeParameter {
                name,
                bounds,
                is_out,
                is_in,
            });
            if !self.eat(",") {
                break;
            }
        }
        while !self.at(">") && !self.is_close() {
            self.skip_one();
        }
        self.expect(">");
        self.b.check_parameters(parameters.len());
        parameters
    }

    /// `where T : A, T : B`.
    fn constraints(&mut self, parameters: &mut [TypeParameter]) {
        if !(self.at("where") && self.is_name_at(1)) {
            return;
        }
        self.bump();
        // Of a file that is cut nothing is used, and lists are not longer than they can be.
        while !self.b.ast.is_cut {
            self.annotations();
            let Some(name) = self.name() else {
                return;
            };
            if !self.eat(":") {
                return;
            }
            let bound = self.ty();
            let parameter = parameters
                .iter_mut()
                .find(|parameter| parameter.name.name == name.name);
            if let Some(parameter) = parameter {
                let bounds = std::mem::take(&mut parameter.bounds);
                parameter.bounds = bounds.into_iter().chain([bound]).collect();
                let count = parameter.bounds.len();
                self.b.check_list(count);
                self.mention(name);
            }
            if !self.eat(",") {
                return;
            }
        }
    }

    /// Refers to a type that has no other effect here.
    fn mention(&mut self, name: Ident) {
        let owner = self.b.owner;
        self.placed(false, |reader| {
            let path = TypePath::One(TypePart {
                name,
                arguments: Box::default(),
            });
            let ty = reader.b.ty(TypeRef::Named(path));
            reader.b.annotation(owner, ty, Box::default());
        });
    }

    // Declarations.

    /// Reads a declaration, and returns it in the form for code.
    fn declaration(&mut self) -> Option<ExprId> {
        self.deeper(|reader| {
            let mut modifiers = reader.modifiers();
            let word = reader.text_of(reader.peek(0));
            match word {
                "class" | "interface" => {
                    reader.bump();
                    let kind = match word {
                        "interface" => ClassKind::Interface,
                        _ if modifiers.is_enum => ClassKind::Enum,
                        _ if modifiers.is_annotation => ClassKind::Annotation,
                        _ => ClassKind::Class,
                    };
                    Some(reader.class(modifiers, kind))
                }
                "object" => {
                    reader.bump();
                    Some(reader.class(modifiers, ClassKind::Object))
                }
                "fun" if reader.is_at(1, "interface") => {
                    reader.bump();
                    reader.bump();
                    modifiers.flags.add(Flags::FUN);
                    Some(reader.class(modifiers, ClassKind::Interface))
                }
                "fun" => Some(reader.function(modifiers)),
                "val" | "var" => reader.property(modifiers),
                "typealias" => {
                    reader.alias(modifiers);
                    None
                }
                "constructor" => {
                    reader.constructor(modifiers);
                    None
                }
                "init" => {
                    let member = reader.b.member(Member {
                        kind: MemberKind::Initializer,
                        flags: Flags::PRIMARY,
                        ..Member::default()
                    });
                    reader.bump();
                    reader.member_code(member, false, Self::block);
                    None
                }
                _ => {
                    reader.skip_one();
                    None
                }
            }
        })
    }

    /// Reads the code of a member.
    fn member_code(
        &mut self,
        member: MemberIndex,
        is_fact: bool,
        read: impl FnOnce(&mut Self) -> ExprId,
    ) {
        let body = self.code_in(member, is_fact, read);
        self.b.member_mut(member).body = Some(body);
    }

    fn code_in(
        &mut self,
        member: MemberIndex,
        is_fact: bool,
        read: impl FnOnce(&mut Self) -> ExprId,
    ) -> Body {
        let around = self.b.enter(Owner::Member(member));
        let code = self.b.enter_code(member);
        let first = self.at;
        let is_block = self.at("{");
        let start = self.peek(0).start;
        let root = self.placed(is_fact, |reader| reader.in_lines(read));
        let end = self.tokens[self.at.saturating_sub(1)].end;
        self.b.leave_code(member, code, Span { start, end });
        let is_whole = is_block
            && self
                .ends
                .get(first)
                .is_some_and(|end| *end as usize == self.at);
        let is_broken = self.b.member_mut(member).flags.has(Flags::BROKEN);
        if code.is_none() && is_broken && !is_whole {
            // It can contain the next declarations, too.
            self.b.broken();
        }
        self.b.leave(around);
        Body { is_fact, root }
    }

    fn class(&mut self, modifiers: Modifiers<'s>, kind: ClassKind) -> ExprId {
        let name = self.name();
        let mut flags = modifiers.flags;
        let is_nested = !matches!(self.b.owner, Owner::File);
        let is_inner = modifiers.is_inner || matches!(self.b.owner, Owner::Member(_));
        flags.add(match is_nested && is_inner {
            true => Flags::INNER,
            false => Flags::STATIC,
        });
        let name = match name {
            Some(name) => self.word(name),
            // The keyword stands for the name.
            None if modifiers.is_companion => {
                let keyword = self.tokens[self.at.saturating_sub(1)];
                Word::new("Companion", keyword.span())
            }
            None => {
                self.b.broken();
                Word::default()
            }
        };
        let class = Class {
            name,
            kind,
            flags,
            ..Class::default()
        };
        let index = self.b.class(class);
        self.class_rest(index, true);
        if matches!(self.b.owner, Owner::Member(_)) {
            self.b.previous = Some(index);
        }
        self.b.expr(Expr::Class(index))
    }

    /// Everything behind the name of a class.
    fn class_rest(&mut self, index: ClassIndex, is_named: bool) {
        let around = self.b.enter(Owner::Class(index));
        let no_lambda = std::mem::replace(&mut self.no_lambda, false);
        let ignores_lines = std::mem::replace(&mut self.ignores_lines, false);
        let kind = self.b.class_mut(index).kind;
        let breaks = self.b.breaks;
        let mut parameters = self.placed(true, Self::type_parameters);
        if is_named && !matches!(kind, ClassKind::Interface | ClassKind::Object) {
            let start = self.after_modifiers();
            if self.at("(") || self.is_at(start, "constructor") {
                let modifiers = self.modifiers();
                let word = self.at("constructor").then(|| self.bump().span());
                self.primary_constructor(modifiers.flags, word);
            }
        }
        if self.eat(":") {
            self.supers(index);
        }
        self.placed(true, |reader| reader.constraints(&mut parameters));
        let class = self.b.class_mut(index);
        class.parameters = parameters.into();
        let is_broken = self.b.breaks != breaks;
        if self.eat("{") {
            if kind == ClassKind::Enum {
                self.constants();
            }
            self.class_body();
        }
        self.no_lambda = no_lambda;
        self.ignores_lines = ignores_lines;
        self.b.leave(around);
        if is_broken {
            // `class A(` can contain the next declarations, too.
            self.b.broken();
        }
    }

    fn class_body(&mut self) {
        let mut is_static = false;
        while !self.at("}") && !self.is_end() || is_static {
            if self.eat(";") {
                continue;
            }
            // What is in the block belongs to the class.
            if !is_static && self.at("companion") && self.is_at(1, "{") {
                self.bump();
                self.bump();
                is_static = true;
                continue;
            }
            if is_static && (self.is_close() || self.is_end()) {
                self.expect("}");
                is_static = false;
                continue;
            }
            self.is_static = is_static;
            if self.is_declaration(true) {
                self.declaration();
            } else {
                self.skip_one();
            }
        }
        self.expect("}");
    }

    /// The parameters of the main constructor, which can be properties too.
    fn primary_constructor(&mut self, flags: Flags, word: Option<Span>) {
        let mut flags = flags;
        flags.add(Flags::PRIMARY);
        let member = self.b.member(Member {
            kind: MemberKind::Constructor,
            name: Word::new("", word.unwrap_or(Span::NONE)),
            flags,
            ..Member::default()
        });
        if self.at("(") {
            let values = self.values(false);
            self.b.member_mut(member).values = values.into();
        }
    }

    /// `(a: A, vararg b: B = c)`. With `val`, a parameter is a property of the class around it.
    fn values(&mut self, is_context: bool) -> Vec<Parameter> {
        let mut values = Vec::new();
        self.bump();
        while !self.is_close() {
            let before = self.at;
            let modifiers = self.modifiers();
            let is_var = self.at("var");
            let is_property = (is_var || self.at("val")) && self.is_name_at(1);
            if is_property {
                self.bump();
            }
            let name = match self.is_at(1, ":") || !is_context {
                true => self.name(),
                false => None,
            };
            let has_name = name.is_some();
            let name = name.map(|name| self.word(name)).unwrap_or_default();
            let mut ty = None;
            let start = self.at;
            if self.eat(":") || is_context && !has_name {
                ty = Some(self.placed(true, Self::ty));
            }
            let mut property = None;
            if is_property {
                let mut flags = modifiers.flags;
                flags.add(Flags::FROM_PARAMETER);
                if is_var {
                    flags.add(Flags::VAR);
                }
                // Both have the type, and every type belongs to one place.
                let end = std::mem::replace(&mut self.at, start);
                let again = self.eat(":").then(|| self.placed(true, Self::ty));
                self.at = end;
                let again = match (again, modifiers.flags.has(Flags::VARARGS)) {
                    (Some(ty), true) => {
                        Some(self.placed(true, |reader| reader.b.ty(TypeRef::Array(ty))))
                    }
                    (again, _) => again,
                };
                let other_names = java_names(&modifiers, &name.text, true);
                let mut own = Member {
                    kind: MemberKind::Property,
                    name: name.clone(),
                    flags,
                    ty: again,
                    ..Member::default()
                };
                own.with_more(|more| more.other_names = other_names);
                property = Some(self.b.member(own));
            }
            let mut default = None;
            if self.eat("=") {
                let root = self.placed(false, |reader| reader.in_parentheses(Self::expr));
                default = Some(Body {
                    is_fact: false,
                    root,
                });
            }
            if has_name || ty.is_some() {
                values.push(Parameter {
                    name,
                    ty,
                    is_vararg: modifiers.flags.has(Flags::VARARGS),
                    has_default: default.is_some(),
                    is_context,
                    property,
                    default,
                });
            }
            if !self.eat(",") {
                break;
            }
            if self.at == before {
                break;
            }
        }
        self.close(")");
        self.b.check_list(values.len());
        values
    }

    /// What a class extends, with calls of constructors and objects that do the work.
    fn supers(&mut self, index: ClassIndex) {
        let mut supers = Vec::new();
        loop {
            self.annotations();
            if self.is_close() || self.at("{") {
                break;
            }
            let (ty, name) = self.placed(true, |reader| {
                let ty = reader.ty();
                let name = match reader.b.code().types.get(ty.at()) {
                    Some(TypeRef::Named(path)) => path.last().map(|part| part.name.span),
                    _ => None,
                };
                (ty, name)
            });
            let end = self.tokens[self.at.saturating_sub(1)].span();
            let is_called = self.at("(") && !self.is_first();
            if is_called {
                let around = self.b.enter(Owner::Class(index));
                let member = self.b.member(Member {
                    kind: MemberKind::Initializer,
                    flags: Flags::PRIMARY,
                    ..Member::default()
                });
                self.member_code(member, false, |reader| {
                    let arguments = reader.arguments();
                    reader.b.expr(Expr::Construct(Box::new(Construct {
                        what: Constructed::Super,
                        outer: None,
                        arguments,
                        span: name.unwrap_or(end),
                    })))
                });
                self.b.leave(around);
            } else if self.eat("by") {
                self.no_lambda = true;
                self.b.ast.facts.classes[index.at()]
                    .flags
                    .add(Flags::DELEGATED);
                let before = self.b.enter(Owner::Class(index));
                let member = self.b.member(Member {
                    kind: MemberKind::Initializer,
                    flags: Flags::PRIMARY,
                    ..Member::default()
                });
                let around = self.b.enter(Owner::Member(member));
                let root = self.placed(false, Self::expr);
                self.b.leave(around);
                self.b.leave(before);
                self.b.member_mut(member).body = Some(Body {
                    is_fact: false,
                    root,
                });
                self.no_lambda = false;
            }
            supers.push(Super { ty, is_called });
            if !self.eat(",") {
                break;
            }
        }
        self.b.check_list(supers.len());
        self.b.class_mut(index).supers = supers.into();
    }

    fn constants(&mut self) {
        loop {
            if self.at("}") || self.is_end() || self.eat(";") {
                return;
            }
            let modifiers = match self.at("@") {
                true => self.modifiers(),
                false => Modifiers::default(),
            };
            let Some(name) = self.name() else {
                return self.b.broken();
            };
            let mut flags = modifiers.flags;
            flags.add(Flags::STATIC);
            let member = self.b.member(Member {
                kind: MemberKind::EnumConstant,
                name: self.word(name),
                flags,
                ..Member::default()
            });
            self.member_code(member, false, |reader| {
                let arguments = match reader.at("(") {
                    true => reader.arguments(),
                    false => Box::default(),
                };
                reader.b.expr(Expr::Construct(Box::new(Construct {
                    what: Constructed::This,
                    outer: None,
                    arguments,
                    span: name.span,
                })))
            });
            if self.at("{") {
                let around = self.b.enter(Owner::Member(member));
                let class = self.b.class(Class {
                    kind: ClassKind::Anonymous,
                    flags: Flags::INNER,
                    ..Class::default()
                });
                self.deeper(|reader| reader.class_rest(class, false));
                self.b.leave(around);
                let member = self.b.member_mut(member);
                member.with_more(|more| more.constant_class = Some(class));
            }
            if !self.eat(",") && !self.at(";") && !self.at("}") {
                return self.b.broken();
            }
        }
    }

    /// The receiver and the name of a function or property.
    fn receiver_and_name(&mut self, flags: &mut Flags) -> (Option<TypeId>, Ident) {
        self.annotations();
        self.placed(true, |reader| {
            if reader.at("(") {
                let receiver = reader.ty();
                if matches!(
                    reader.b.code().types.get(receiver.at()),
                    Some(TypeRef::Nullable(_))
                ) {
                    flags.add(Flags::FOR_NULL);
                }
                if !reader.eat(".") {
                    reader.eat("?.");
                }
                let name = reader.name();
                if name.is_none() {
                    reader.b.broken();
                }
                return (Some(receiver), name.unwrap_or_default());
            }
            let mut path = reader.type_path();
            let is_nullable = reader.at_any(&["?", "?."]);
            if is_nullable {
                flags.add(Flags::FOR_NULL);
            }
            if reader.at("?") {
                reader.bump();
            }
            if (reader.at("?.") || reader.at(".")) && reader.is_name_at(1) {
                reader.bump();
                let mut receiver = reader.b.ty(TypeRef::Named(path.into()));
                if is_nullable {
                    receiver = reader.b.ty(TypeRef::Nullable(receiver));
                }
                return (Some(receiver), reader.name().unwrap_or_default());
            }
            let Some(name) = path.pop() else {
                reader.b.broken();
                return (None, Ident::default());
            };
            let receiver = (!path.is_empty()).then(|| reader.b.ty(TypeRef::Named(path.into())));
            (receiver, name.name)
        })
    }

    fn function(&mut self, modifiers: Modifiers<'s>) -> ExprId {
        let breaks = self.b.breaks;
        self.bump();
        let mut flags = modifiers.flags;
        let member = self.b.member(Member {
            kind: MemberKind::Method,
            ..Member::default()
        });
        let around = self.b.enter(Owner::Member(member));
        let mut parameters = self.placed(true, Self::type_parameters);
        let (receiver, name) = self.receiver_and_name(&mut flags);
        let mut values = modifiers.contexts.clone();
        match self.at("(") {
            true => values.extend(self.values(false)),
            // Somebody writes it just now.
            false => self.b.broken(),
        }
        let ty = match self.eat(":") {
            true => Some(self.placed(true, Self::ty)),
            false => None,
        };
        self.placed(true, |reader| reader.constraints(&mut parameters));
        self.b.leave(around);
        let is_value = self.at("=");
        // Without any code, it can be that somebody still writes it.
        if ty.is_none() && !self.at("{") {
            flags.add(Flags::INFERRED);
        }
        if self.is_in_interface() && !is_value && !self.at("{") {
            flags.add(Flags::ABSTRACT);
        }
        let name = self.word(name);
        let mut other_names = java_names(&modifiers, &name.text, false);
        if flags.has(Flags::OVERRIDE) {
            // It can be the getter or setter of a class in Java.
            let property = java::property_name(&name.text, values.len());
            other_names.extend(property.map(|property| Name::of(&property)));
        }
        let member_ref = self.b.member_mut(member);
        member_ref.name = name;
        member_ref.flags = flags;
        member_ref.with_more(|more| {
            more.other_names = other_names;
            more.parameters = parameters.into();
            more.receiver = receiver;
        });
        member_ref.values = values.into();
        member_ref.ty = ty;
        if breaks != self.b.breaks {
            // The code can belong to the next function.
            self.b.flag(member, Flags::BROKEN);
        }
        if self.eat("=") {
            self.member_code(member, ty.is_none(), Self::expr);
        } else if self.at("{") {
            if self.is_at(1, "contract") && self.is_at(2, "{") {
                // Most say how often a lambda runs, and only `implies` is about types.
                let ends = |at: &usize| self.is_at(*at, "}") || self.is_at(*at, "implies");
                let end = (3..MAX_LOOK_AHEAD).find(ends);
                if end.is_none_or(|end| self.is_at(end, "implies")) {
                    self.b.flag(member, Flags::CONTRACT);
                }
            }
            self.member_code(member, false, Self::block);
        }
        self.b.expr(Expr::Function(member))
    }

    fn is_in_interface(&self) -> bool {
        match self.b.owner {
            Owner::Class(class) => {
                self.b.ast.facts.classes[class.at()].kind == ClassKind::Interface
            }
            _ => false,
        }
    }

    fn constructor(&mut self, modifiers: Modifiers<'s>) {
        let word = self.bump();
        let member = self.b.member(Member {
            kind: MemberKind::Constructor,
            name: Word::new("", word.span()),
            flags: modifiers.flags,
            ..Member::default()
        });
        let around = self.b.enter(Owner::Member(member));
        if self.at("(") {
            let breaks = self.b.breaks;
            let values = self.values(false);
            self.b.member_mut(member).values = values.into();
            if breaks != self.b.breaks {
                self.b.flag(member, Flags::BROKEN);
            }
        }
        self.b.leave(around);
        self.member_code(member, false, |reader| {
            let mut parts = Vec::new();
            if reader.eat(":") {
                let what = match reader.at("super") {
                    true => Constructed::Super,
                    false => Constructed::This,
                };
                let span = reader.bump().span();
                let arguments = match reader.at("(") {
                    true => reader.arguments(),
                    false => Box::default(),
                };
                parts.push(reader.b.expr(Expr::Construct(Box::new(Construct {
                    what,
                    outer: None,
                    arguments,
                    span,
                }))));
            }
            if reader.at("{") {
                parts.push(reader.block());
            }
            reader.b.expr(Expr::Sequence(parts.into()))
        });
    }

    fn alias(&mut self, modifiers: Modifiers<'s>) {
        self.bump();
        let Some(name) = self.name() else {
            return;
        };
        let member = self.b.member(Member {
            kind: MemberKind::Alias,
            name: self.word(name),
            flags: modifiers.flags,
            ..Member::default()
        });
        let around = self.b.enter(Owner::Member(member));
        let parameters = self.placed(true, Self::type_parameters);
        if self.eat("=") {
            let ty = self.placed(true, Self::ty);
            self.b.member_mut(member).ty = Some(ty);
        }
        let member = self.b.member_mut(member);
        member.with_more(|more| more.parameters = parameters.into());
        self.b.leave(around);
    }

    /// Reads a property of a class or file, or a variable in code.
    fn property(&mut self, modifiers: Modifiers<'s>) -> Option<ExprId> {
        if matches!(self.b.owner, Owner::Member(_)) {
            return Some(self.variable());
        }
        let mut flags = modifiers.flags;
        if self.at("var") {
            flags.add(Flags::VAR);
        }
        self.bump();
        let member = self.b.member(Member {
            kind: MemberKind::Property,
            ..Member::default()
        });
        let around = self.b.enter(Owner::Member(member));
        let mut parameters = self.placed(true, Self::type_parameters);
        if self.at("(")
            && self
                .scan_brackets(0)
                .is_some_and(|end| self.is_at(end, "="))
        {
            // Scripts can take values apart at the top.
            self.b.leave(around);
            self.pattern();
            self.eat("=");
            self.member_code(member, false, Self::expr);
            return None;
        }
        let (receiver, name) = self.receiver_and_name(&mut flags);
        let mut ty = match self.eat(":") {
            true => Some(self.placed(true, Self::ty)),
            false => None,
        };
        self.placed(true, |reader| reader.constraints(&mut parameters));
        self.b.leave(around);
        let mut is_inferred = ty.is_none();
        let mut value = None;
        if self.at("=") || self.at("by") {
            if self.at("by") {
                flags.add(Flags::DELEGATED);
            }
            self.bump();
            value = Some(self.code_in(member, is_inferred, Self::expr));
        }
        self.eat(";");
        let mut getter = None;
        let mut setter = None;
        loop {
            let at = self.after_modifiers();
            let is_getter = self.is_at(at, "get");
            let is_field = value.is_none()
                && self.is_at(at, "field")
                && (self.is_at(at + 1, "=") || self.is_at(at + 1, ":"));
            if is_field {
                // What the property has in the class, with a type that is only known there.
                self.modifiers();
                self.bump();
                value = Some(self.code_in(member, false, |reader| {
                    let ty = reader.eat(":").then(|| reader.ty());
                    reader.expect("=");
                    let on = reader.expr();
                    match ty {
                        Some(ty) => reader.b.expr(Expr::Cast {
                            on,
                            ty,
                            is_safe: false,
                        }),
                        None => on,
                    }
                }));
                self.eat(";");
                continue;
            }
            if !is_getter && !self.is_at(at, "set") {
                break;
            }
            let has_body = self.is_at(at + 1, "(");
            let is_bare = self.peek(at + 1).is_first
                || self.is_at(at + 1, "}")
                || self.is_at(at + 1, ";")
                || self.is_at(at + 1, "=")
                || self.peek(at + 1).token == Token::End;
            if !has_body && !is_bare {
                break;
            }
            self.modifiers();
            self.bump();
            if !has_body {
                self.eat(";");
                continue;
            }
            self.bump();
            let around = self.b.enter(Owner::Member(member));
            let parameter = self.modifiers_and_name();
            if self.eat(":") {
                self.placed(true, Self::ty);
            }
            self.eat(",");
            self.close(")");
            if self.eat(":") {
                let written = self.placed(true, Self::ty);
                if is_getter && ty.is_none() {
                    ty = Some(written);
                    is_inferred = false;
                }
            }
            self.b.leave(around);
            let is_fact = is_getter && is_inferred && value.is_none() && self.at("=");
            let body = if self.eat("=") {
                Some(self.code_in(member, is_fact, |reader| match is_getter {
                    true => reader.expr(),
                    false => reader.statement_or_missing(),
                }))
            } else if self.at("{") {
                Some(self.code_in(member, false, Self::block))
            } else {
                None
            };
            match (is_getter, body) {
                (true, body) => {
                    flags.add(Flags::GETTER);
                    getter = body;
                }
                (false, Some(body)) => {
                    setter = Some(Box::new(Setter {
                        value: parameter,
                        body,
                    }));
                }
                _ => {}
            }
            self.eat(";");
        }
        if is_inferred {
            flags.add(Flags::INFERRED);
        }
        if self.is_in_interface() && getter.is_none() && value.is_none() {
            flags.add(Flags::ABSTRACT);
        }
        if ty.is_none() && getter.is_none() && value.is_none() {
            self.b.broken();
        }
        let name = self.word(name);
        let property = self.b.member_mut(member);
        property.with_more(|more| {
            more.other_names = java_names(&modifiers, &name.text, true);
            more.parameters = parameters.into();
            more.receiver = receiver;
            more.getter = getter;
            more.setter = setter;
        });
        property.values = modifiers.contexts.into();
        property.name = name;
        property.flags = flags;
        property.ty = ty;
        property.body = value;
        None
    }

    fn modifiers_and_name(&mut self) -> Ident {
        self.modifiers();
        self.name().unwrap_or_default()
    }

    // Code.

    /// `val pattern = value` in code.
    fn variable(&mut self) -> ExprId {
        let is_fixed = self.at("val");
        self.bump();
        if self.at("<") {
            self.placed(true, Self::type_parameters);
        }
        let pattern = self.pattern();
        let is_delegated = self.at("by");
        let value = match self.at("=") || is_delegated {
            true => {
                self.bump();
                Some(self.expr())
            }
            false => None,
        };
        self.b.expr(Expr::Variable(Box::new(Variable {
            pattern,
            value,
            is_delegated,
            is_fixed,
        })))
    }

    /// `name: Type`, `_` or `(a, b)`.
    fn pattern(&mut self) -> Pattern {
        self.annotations();
        if self.at("(") || self.at("[") {
            let end = if self.at("(") { ")" } else { "]" };
            self.bump();
            let parts = self.deeper(|reader| {
                let mut parts = Vec::new();
                while !reader.is_close() {
                    let before = reader.at;
                    let is_named = reader.at("val") || reader.at("var");
                    if is_named {
                        reader.bump();
                    }
                    let mut part = reader.pattern();
                    let other = reader.eat("=").then(|| reader.name()).flatten();
                    if let (true, Pattern::Name { name, ty }) = (is_named, &part) {
                        part = Pattern::Property {
                            name: *name,
                            ty: *ty,
                            property: other.unwrap_or(*name),
                        };
                    }
                    parts.push(part);
                    if !reader.eat(",") || reader.at == before {
                        break;
                    }
                }
                parts
            });
            self.close(end);
            if self.eat(":") {
                self.ty();
            }
            return Pattern::Parts(parts.into());
        }
        let Some(name) = self.name() else {
            self.b.broken();
            return Pattern::Any;
        };
        let ty = self.eat(":").then(|| self.ty());
        match name.name == Name::of("_") {
            true => Pattern::Any,
            false => Pattern::Name { name, ty },
        }
    }

    fn block(&mut self) -> ExprId {
        if !self.eat("{") {
            return self.missing();
        }
        let statements = self.deeper(Self::statements);
        self.close("}");
        self.b.expr(Expr::Block(statements.into()))
    }

    /// Statements up to the end of the block.
    fn statements(&mut self) -> Vec<ExprId> {
        let previous = self.b.previous;
        let mut statements = Vec::new();
        while !self.is_close() {
            if self.eat(";") {
                continue;
            }
            let before = self.at;
            statements.extend(self.statement());
            if self.at == before {
                self.skip_one();
            }
            // The next one starts in another line or after a semicolon.
            if !self.is_close() && !self.at(";") && !self.tokens[self.at].is_first {
                self.b.broken();
            }
        }
        self.b.previous = previous;
        statements
    }

    fn statement_or_missing(&mut self) -> ExprId {
        let statement = self.statement();
        statement.unwrap_or_else(|| self.nothing())
    }

    fn statement(&mut self) -> Option<ExprId> {
        self.in_lines(|reader| reader.deeper(Self::statement_inside))
    }

    fn statement_inside(&mut self) -> Option<ExprId> {
        let label = self.label.take();
        if self.is_declaration(false) {
            return self.declaration();
        }
        while self.at("@") {
            self.annotation(&mut Modifiers::default(), None, false);
        }
        if self.at_any(&["(", "["]) && (self.is_at(1, "val") || self.is_at(1, "var")) {
            let pattern = self.pattern();
            let value = self.eat("=").then(|| self.expr());
            if value.is_none() {
                self.b.broken();
            }
            return Some(self.b.expr(Expr::Variable(Box::new(Variable {
                pattern,
                value,
                is_delegated: false,
                is_fixed: false,
            }))));
        }
        if self.is_label() {
            let lexeme = self.bump();
            let label = self.ident(lexeme);
            self.bump();
            self.label = self
                .text
                .get(label.span.start as usize..label.span.end as usize);
            let body = self.statement()?;
            return Some(self.b.expr(Expr::Labeled { label, body }));
        }
        match self.text_of(self.peek(0)) {
            "for" => {
                self.breaks.enter(label, true);
                let read = self.repeated(Self::for_loop);
                self.breaks.leave();
                return Some(read);
            }
            "while" => {
                return Some(self.repeated(|reader| {
                    reader.bump();
                    let is_endless = reader.is_at(1, "true") && reader.is_at(2, ")");
                    reader.breaks.enter(label, true);
                    let condition = reader.condition();
                    let body = reader.branch();
                    let exit = reader.breaks.leave_loop(is_endless);
                    reader.b.expr(Expr::While {
                        condition,
                        body,
                        is_after: false,
                        exit,
                    })
                }));
            }
            "do" => {
                return Some(self.repeated(|reader| {
                    reader.bump();
                    reader.breaks.enter(label, true);
                    let body = match reader.at("while") {
                        true => reader.nothing(),
                        false => reader.branch(),
                    };
                    reader.expect("while");
                    let is_endless = reader.is_at(1, "true") && reader.is_at(2, ")");
                    let condition = reader.condition();
                    let exit = reader.breaks.leave_loop(is_endless);
                    reader.b.expr(Expr::While {
                        condition,
                        body,
                        is_after: true,
                        exit,
                    })
                }));
            }
            _ => {}
        }
        let left = self.expr();
        let operator = match self.text_of(self.peek(0)) {
            _ if self.peek(0).token != Token::Sign => return Some(left),
            "=" => None,
            "+=" => Some(Operator::Add),
            "-=" => Some(Operator::Subtract),
            "*=" => Some(Operator::Multiply),
            "/=" => Some(Operator::Divide),
            "%=" => Some(Operator::Remainder),
            _ => return Some(left),
        };
        let span = self.bump().span();
        let right = self.expr();
        self.assigned += 1;
        Some(self.b.expr(Expr::Assign {
            operator,
            left,
            right,
            span,
        }))
    }

    /// A loop, with what to forget at its start.
    fn repeated(&mut self, read: impl FnOnce(&mut Self) -> ExprId) -> ExprId {
        let start = self.start();
        let read = read(self);
        match self.repeats(start) {
            Some(repeats) => self.b.expr(Expr::Sequence(Box::new([repeats, read]))),
            None => read,
        }
    }

    /// Where code starts that can run more than once, and how many assignments were before it.
    fn start(&mut self) -> (ExprId, usize) {
        (ExprId(self.b.code().exprs.len() as u32), self.assigned)
    }

    fn repeats(&mut self, start: (ExprId, usize)) -> Option<ExprId> {
        (self.assigned != start.1).then(|| self.b.expr(Expr::Repeats(start.0)))
    }

    /// `label@`.
    fn is_label(&self) -> bool {
        let is_after = |reader: &Self| {
            let lexeme = reader.peek(2);
            let is_loop = matches!(reader.text_of(lexeme), "for" | "while" | "do" | "{");
            is_loop || !reader.is_glued(2)
        };
        self.is_name_at(0) && self.is_at(1, "@") && self.is_glued(1) && is_after(self)
    }

    /// Something in parentheses.
    fn condition(&mut self) -> ExprId {
        if !self.eat("(") {
            return self.missing();
        }
        let condition = self.in_parentheses(Self::expr);
        self.close(")");
        condition
    }

    /// The body of a loop or condition. With parameters it is a lambda and not a block.
    fn branch(&mut self) -> ExprId {
        if self.at("{") && !self.has_lambda_parameters(1) {
            return self.block();
        }
        if self.at(";") {
            return self.nothing();
        }
        if self.is_declaration(false) {
            // Kotlin does not allow that. Somebody is still writing what belongs in front of it.
            self.b.broken();
        }
        self.statement_or_missing()
    }

    fn for_loop(&mut self) -> ExprId {
        self.bump();
        if !self.eat("(") {
            return self.missing();
        }
        self.annotations();
        if self.at("val") || self.at("var") {
            self.bump();
        }
        let pattern = self.pattern();
        self.expect("in");
        let values = self.in_parentheses(Self::expr);
        self.close(")");
        let body = self.branch();
        self.b.expr(Expr::ForEach(Box::new(ForEach {
            pattern,
            values,
            body,
        })))
    }

    fn expr(&mut self) -> ExprId {
        let found = self.deeper(|reader| Some(reader.binary(1)));
        found.unwrap_or_else(|| self.missing())
    }

    /// Operators from a level of precedence upwards. Chains go to the left in a loop.
    fn binary(&mut self, lowest: u8) -> ExprId {
        let mut left = self.prefix();
        loop {
            let lexeme = self.peek(0);
            let text = self.text_of(lexeme);
            let (operator, level) = match (lexeme.token, text) {
                (Token::Sign, "||") => (Some(Operator::Or), 1),
                (Token::Sign, "&&") => (Some(Operator::And), 2),
                (Token::Sign, "?:") => (Some(Operator::Elvis), 6),
                (Token::Word, "as") => (None, 11),
                _ if lexeme.is_first => return left,
                (Token::Sign, "==") => (Some(Operator::Equal), 3),
                (Token::Sign, "===") => (Some(Operator::Identical), 3),
                (Token::Sign, "!=" | "!==") => (Some(Operator::Unequal), 3),
                (Token::Sign, "<" | ">" | "<=" | ">=") => (Some(Operator::Less), 4),
                (Token::Word, "in") => (Some(Operator::In), 5),
                (Token::Word, "is") => (None, 5),
                (Token::Sign, "!") if self.is_at(1, "in") && self.is_glued(1) => {
                    (Some(Operator::In), 5)
                }
                (Token::Sign, "!") if self.is_at(1, "is") && self.is_glued(1) => (None, 5),
                (Token::Sign, "..") => (Some(Operator::Range), 8),
                (Token::Sign, "..<") => (Some(Operator::RangeUntil), 8),
                (Token::Sign, "+") => (Some(Operator::Add), 9),
                (Token::Sign, "-") => (Some(Operator::Subtract), 9),
                (Token::Sign, "*") => (Some(Operator::Multiply), 10),
                (Token::Sign, "/") => (Some(Operator::Divide), 10),
                (Token::Sign, "%") => (Some(Operator::Remainder), 10),
                // `class A : B by c where ..` goes on with the class.
                (Token::Word, "where") if self.no_lambda => return left,
                (Token::Word | Token::Quoted, _) if self.is_name_at(0) => (None, 7),
                _ => return left,
            };
            if level < lowest {
                return left;
            }
            let is_negated = self.eat("!");
            let sign = self.bump();
            left = match (operator, level) {
                (None, 11) => {
                    let is_safe = self.eat("?");
                    let ty = self.ty();
                    self.b.expr(Expr::Cast {
                        on: left,
                        ty,
                        is_safe,
                    })
                }
                (None, 5) => {
                    let ty = self.ty();
                    self.b.expr(Expr::Is {
                        on: left,
                        pattern: Pattern::Type(ty),
                        is_negated,
                    })
                }
                (None, _) => {
                    let name = self.ident(sign);
                    let right = self.binary(level + 1);
                    self.b.expr(Expr::Infix { left, name, right })
                }
                (Some(operator), _) => {
                    let right = self.binary(level + 1);
                    self.b.expr(Expr::Binary {
                        operator,
                        left,
                        right,
                        span: sign.span(),
                    })
                }
            };
        }
    }

    fn prefix(&mut self) -> ExprId {
        let mut operators = Vec::new();
        loop {
            let lexeme = self.peek(0);
            let operator = match self.text_of(lexeme) {
                _ if lexeme.token != Token::Sign => break,
                "@" => {
                    self.annotation(&mut Modifiers::default(), None, false);
                    continue;
                }
                "-" => Operator::Minus,
                "+" => Operator::Plus,
                "!" => Operator::Not,
                "!!" => {
                    self.bump();
                    operators.extend([(Operator::Not, Span::NONE); 2]);
                    continue;
                }
                "++" => Operator::Increment,
                "--" => Operator::Decrement,
                _ => break,
            };
            self.bump();
            operators.push((operator, lexeme.span()));
        }
        let mut found = self.postfix();
        while let Some((operator, span)) = operators.pop() {
            found = self.b.expr(Expr::Unary {
                operator,
                on: found,
                span,
            });
        }
        found
    }

    /// Whether the token there can follow the type arguments of a call.
    fn has_type_arguments(&self) -> bool {
        let Some(end) = self.scan_type_arguments(0, 0) else {
            return false;
        };
        let next = self.peek(end);
        next.token != Token::End
            && (["(", "{", "::", "?.", "."]
                .iter()
                .any(|text| self.is_at(end, text))
                && (!next.is_first || self.is_at(end, "{"))
                || self.is_at(end, "?") && self.is_at(end + 1, "::"))
    }

    fn postfix(&mut self) -> ExprId {
        let start = self.at;
        let mut link = match self.name() {
            Some(name) if self.at("@") && self.is_glued(0) && self.at == start + 1 => {
                // A label in front of a lambda or loop.
                self.bump();
                let body = self.deeper(|reader| Some(reader.postfix()));
                let body = body.unwrap_or_else(|| self.missing());
                Link::Expr(self.b.expr(Expr::Labeled { label: name, body }))
            }
            Some(name) => Link::Name(name),
            None => Link::Expr(self.primary()),
        };
        loop {
            let lexeme = self.peek(0);
            if self.is_at_label() && !lexeme.is_first && !self.no_lambda {
                link = self.call(link, Box::default());
                continue;
            }
            if lexeme.token != Token::Sign {
                break;
            }
            let text = self.text_of(lexeme);
            if lexeme.is_first && !matches!(text, "." | "?.") {
                break;
            }
            link = match text {
                "." | "?." => {
                    if self.is_at(1, "(") {
                        // `value.(function)(argument)`.
                        self.bump();
                        let on = self.finish(link);
                        let function = self.primary();
                        Link::Expr(self.b.expr(Expr::Unknown(Box::new([on, function]))))
                    } else {
                        self.bump();
                        let on = self.finish(link);
                        match self.name() {
                            Some(name) => Link::Field(on, name, text == "?."),
                            None => {
                                // The name is still missing while somebody writes it.
                                self.b.broken();
                                Link::Expr(self.b.expr(Expr::Unknown(Box::new([on]))))
                            }
                        }
                    }
                }
                "(" => self.call(link, Box::default()),
                "{" if !self.no_lambda => self.call(link, Box::default()),
                "<" if !matches!(link, Link::Expr(_)) && self.has_type_arguments() => {
                    let is_call = {
                        let end = self.scan_type_arguments(0, 0);
                        end.is_some_and(|end| self.is_at(end, "(") || self.is_at(end, "{"))
                    };
                    if is_call {
                        let types = self.type_arguments();
                        self.call(link, types)
                    } else {
                        // `List<String>::size`. The arguments only name types.
                        let on = self.finish(link);
                        let types = self.type_arguments();
                        let types = types.iter().map(|ty| self.b.expr(Expr::Type(*ty)));
                        let parts = types.collect::<Vec<_>>();
                        if parts.is_empty() {
                            Link::Expr(on)
                        } else {
                            let mut all = vec![on];
                            all.extend(parts);
                            Link::Expr(self.b.expr(Expr::Sequence(all.into())))
                        }
                    }
                }
                "[" => {
                    let span = self.bump().span();
                    let on = self.finish(link);
                    let arguments = self.in_parentheses(|reader| {
                        let mut arguments = Vec::new();
                        while !reader.is_close() {
                            arguments.push(reader.expr());
                            if !reader.eat(",") {
                                break;
                            }
                        }
                        arguments
                    });
                    self.close("]");
                    Link::Expr(self.b.expr(Expr::Index {
                        on,
                        arguments: arguments.into(),
                        span,
                    }))
                }
                "!!" | "++" | "--" => {
                    let operator = match text {
                        "!!" => Operator::NotNull,
                        "++" => Operator::Increment,
                        _ => Operator::Decrement,
                    };
                    let on = self.finish(link);
                    let span = self.bump().span();
                    Link::Expr(self.b.expr(Expr::Unary { operator, on, span }))
                }
                "?" | "::" if text == "::" || self.is_at(1, "::") => {
                    let is_for_null = self.eat("?");
                    let on = self.finish(link);
                    Link::Expr(self.reference(Some(on), is_for_null))
                }
                "@" if self.is_lambda_after_annotation()
                    && (matches!(link, Link::Expr(_)) || !self.is_glued(0)) =>
                {
                    self.annotations();
                    self.call(link, Box::default())
                }
                _ => break,
            };
        }
        self.finish(link)
    }

    fn is_lambda_after_annotation(&self) -> bool {
        let end = self.scan_annotation(0, 0);
        !self.no_lambda && end.is_some_and(|end| self.is_at(end, "{") && !self.peek(end).is_first)
    }

    fn finish(&mut self, link: Link) -> ExprId {
        match link {
            Link::Expr(expr) => expr,
            Link::Name(name) => self.b.expr(Expr::Name(name)),
            Link::Field(on, name, is_safe) => self.b.expr(Expr::Field { on, name, is_safe }),
        }
    }

    /// Whether a lambda with a label comes next, as in `forEach each@{ .. }`.
    fn is_at_label(&self) -> bool {
        self.is_name_at(0) && self.is_at(1, "@") && self.is_glued(1) && self.is_at(2, "{")
    }

    /// The arguments behind something, with at most one lambda after the parentheses.
    fn call(&mut self, link: Link, types: Box<[TypeId]>) -> Link {
        let span = self.peek(0).span();
        let has_arguments = self.at("(");
        let mut arguments = match has_arguments {
            true => self.arguments().into_vec(),
            false => Vec::new(),
        };
        let is_labeled = self.is_at_label();
        let is_block = self.at("{");
        // Behind arguments, it can start in the next line.
        let is_near = !self.is_first() || is_block && (has_arguments || !types.is_empty());
        let has_trailing = (is_block || is_labeled) && is_near && !self.no_lambda;
        if has_trailing {
            let value = if is_labeled {
                let lexeme = self.bump();
                let label = self.ident(lexeme);
                self.bump();
                let body = self.lambda();
                self.b.expr(Expr::Labeled { label, body })
            } else {
                self.lambda()
            };
            arguments.push(Argument {
                name: None,
                value,
                is_spread: false,
            });
        }
        let arguments = arguments.into();
        let expr = match link {
            Link::Expr(on) => Expr::Invoke(Box::new(Invoke {
                on,
                arguments,
                has_trailing,
                span,
            })),
            Link::Name(name) => Expr::Call(Box::new(Call {
                on: None,
                is_safe: false,
                name,
                types,
                arguments,
                has_trailing,
            })),
            Link::Field(on, name, is_safe) => Expr::Call(Box::new(Call {
                on: Some(on),
                is_safe,
                name,
                types,
                arguments,
                has_trailing,
            })),
        };
        Link::Expr(self.b.expr(expr))
    }

    /// `(a, name = b, *c)`.
    fn arguments(&mut self) -> Box<[Argument]> {
        self.bump();
        let arguments = self.in_parentheses(|reader| {
            let mut arguments = Vec::new();
            while !reader.is_close() {
                let before = reader.at;
                while reader.at("@") {
                    reader.annotation(&mut Modifiers::default(), None, false);
                }
                let name = match reader.is_name_at(0) && reader.is_at(1, "=") {
                    true => reader.name(),
                    false => None,
                };
                if name.is_some() {
                    reader.bump();
                }
                let is_spread = reader.eat("*");
                arguments.push(Argument {
                    name,
                    value: reader.expr(),
                    is_spread,
                });
                if !reader.eat(",") || reader.at == before {
                    break;
                }
            }
            arguments
        });
        self.close(")");
        arguments.into()
    }

    /// What follows `::`.
    fn reference(&mut self, on: Option<ExprId>, is_for_null: bool) -> ExprId {
        self.bump();
        if let (Some(on), true) = (on, self.at("class")) {
            self.bump();
            return self.b.expr(Expr::ClassOf(on));
        }
        let name = self.name();
        match (name, on) {
            (None, Some(on)) => {
                self.b.broken();
                self.b.expr(Expr::Unknown(Box::new([on])))
            }
            (None, None) => self.missing(),
            (name, on) => self.b.expr(Expr::Reference {
                on,
                name,
                is_for_null,
            }),
        }
    }

    fn lambda(&mut self) -> ExprId {
        self.bump();
        let start = self.start();
        let lambda = self.deeper(|reader| {
            reader.in_lines(|reader| {
                let has_parameters = reader.has_lambda_parameters(0);
                let mut parameters = Vec::new();
                if has_parameters {
                    while !reader.at("->") && !reader.is_close() {
                        parameters.push(reader.pattern());
                        if !reader.eat(",") {
                            break;
                        }
                    }
                    reader.eat("->");
                }
                let statements = reader.statements();
                Some((has_parameters, parameters, statements))
            })
        });
        self.close("}");
        let (has_parameters, parameters, mut statements) = lambda.unwrap_or_default();
        if let Some(repeats) = self.repeats(start) {
            statements.insert(0, repeats);
        }
        let body = self.b.expr(Expr::Block(statements.into()));
        self.b.expr(Expr::Lambda(Box::new(Lambda {
            parameters: parameters.into(),
            has_parameters,
            body,
            function: None,
        })))
    }

    fn primary(&mut self) -> ExprId {
        let lexeme = self.peek(0);
        let text = self.text_of(lexeme);
        match lexeme.token {
            Token::Number => {
                self.bump();
                return self.b.expr(Expr::Literal(number(text)));
            }
            Token::Char => {
                self.bump();
                let char = Literal::Primitive(Primitive::Char);
                return self.b.expr(Expr::Literal(char));
            }
            Token::Text => {
                self.bump();
                return self.b.expr(Expr::Literal(Literal::Text));
            }
            Token::TextStart => return self.template(),
            Token::Word | Token::Sign => {}
            _ => return self.missing(),
        }
        match text {
            "true" | "false" => {
                self.bump();
                self.b.expr(Expr::Literal(Literal::Boolean(text == "true")))
            }
            "null" => {
                self.bump();
                self.b.expr(Expr::Literal(Literal::Null))
            }
            "(" => {
                self.bump();
                let inner = self.in_parentheses(Self::expr);
                self.close(")");
                inner
            }
            "{" => self.lambda(),
            "[" => {
                self.bump();
                let parts = self.in_parentheses(|reader| {
                    let mut parts = Vec::new();
                    while !reader.is_close() {
                        parts.push(reader.expr());
                        if !reader.eat(",") {
                            break;
                        }
                    }
                    parts
                });
                self.close("]");
                self.b.expr(Expr::List(parts.into()))
            }
            "::" => self.reference(None, false),
            "this" => {
                self.bump();
                let label = self.label();
                self.b.expr(Expr::This(label))
            }
            "super" => {
                self.bump();
                let mut ty = None;
                if self.at("<") && self.scan_type_arguments(0, 0).is_some() {
                    ty = self.type_arguments().first().copied();
                }
                let label = self.label();
                self.b.expr(Expr::Super { ty, label })
            }
            "if" => self.if_else(),
            "when" => self.when(),
            "try" => self.try_catch(),
            "object" => self.object(),
            // The next declaration, behind something that is not finished.
            "fun" if self.is_first() && self.is_named_function(0) => self.missing(),
            "fun" => self.anonymous_function(),
            "return" => {
                self.bump();
                let label = self.label();
                let value = self.jump_value();
                self.b.expr(Expr::Return { value, label })
            }
            "throw" => {
                self.bump();
                let value = self.expr();
                self.b.expr(Expr::Throw(value))
            }
            "break" | "continue" => {
                let is_break = self.at("break");
                self.bump();
                let label = self.label();
                let label = label.and_then(|label| {
                    let range = label.span.start as usize..label.span.end as usize;
                    self.text.get(range)
                });
                if is_break {
                    self.breaks.jump(label);
                }
                self.b.expr(Expr::Jump)
            }
            _ => self.missing(),
        }
    }

    /// The value behind `return`, which has to be in the same line.
    fn jump_value(&mut self) -> Option<ExprId> {
        let lexeme = self.peek(0);
        let is_over = lexeme.is_first
            || self.is_close()
            || self.at_any(&[
                ",", ";", "else", "?:", "->", "||", "&&", "==", "!=", ".", "?.", "=", "in", "is",
                "as",
            ]);
        (!is_over).then(|| self.expr())
    }

    /// `@label` directly behind a keyword.
    fn label(&mut self) -> Option<Ident> {
        if self.at("@") && self.is_glued(0) && self.is_name_at(1) && self.is_glued(1) {
            self.bump();
            return self.name();
        }
        None
    }

    fn template(&mut self) -> ExprId {
        self.bump();
        let mut parts = Vec::new();
        loop {
            match self.peek(0).token {
                Token::Word | Token::Quoted => {
                    let lexeme = self.bump();
                    let expr = match self.text_of(lexeme) {
                        "this" => Expr::This(None),
                        _ => Expr::Name(self.ident(lexeme)),
                    };
                    parts.push(self.b.expr(expr));
                }
                Token::CodeStart => {
                    self.bump();
                    let inside = self.in_lines(|reader| reader.deeper(Self::statements));
                    parts.extend(inside);
                    while !matches!(self.peek(0).token, Token::CodeEnd | Token::End) {
                        self.skip_one();
                    }
                    self.bump();
                }
                Token::TextEnd => {
                    self.bump();
                    break;
                }
                _ => break,
            }
        }
        self.b.expr(Expr::Template(parts.into()))
    }

    fn if_else(&mut self) -> ExprId {
        let mut branches = Vec::new();
        let mut otherwise = None;
        while self.eat("if") {
            let condition = self.condition();
            let then = match self.at("else") {
                true => self.nothing(),
                false => self.branch(),
            };
            branches.push((condition, then));
            if self.at(";") && self.is_at(1, "else") {
                self.bump();
            }
            // `else ->` belongs to the `when` around it.
            if !self.at("else") || self.is_at(1, "->") {
                break;
            }
            self.bump();
            if !self.at("if") {
                otherwise = Some(self.branch());
                break;
            }
        }
        self.b.expr(Expr::If(Box::new(If {
            branches: branches.into(),
            otherwise,
        })))
    }

    fn when(&mut self) -> ExprId {
        self.bump();
        let mut subject = None;
        let mut variable = None;
        if self.eat("(") {
            self.annotations();
            if self.at("val") {
                self.bump();
                variable = Some(self.pattern());
                self.eat("=");
            }
            subject = Some(self.in_parentheses(Self::expr));
            self.close(")");
        }
        let mut entries = Vec::new();
        if self.eat("{") {
            while !self.is_close() {
                if self.eat(";") {
                    continue;
                }
                let before = self.at;
                entries.push(self.in_lines(Self::when_entry));
                if self.at == before {
                    self.skip_one();
                }
            }
            self.close("}");
        }
        self.b.expr(Expr::When(Box::new(When {
            subject,
            variable,
            entries: entries.into(),
        })))
    }

    fn when_entry(&mut self) -> Entry {
        let mut conditions = Vec::new();
        let mut guard = None;
        let is_else = self.at("else");
        if is_else {
            self.bump();
        }
        while !is_else && !self.at("->") && !self.is_close() {
            let before = self.at;
            let is_negated = self.at("!") && (self.is_at(1, "in") || self.is_at(1, "is"));
            if is_negated {
                self.bump();
            }
            conditions.push(if self.at("in") {
                let span = self.bump().span();
                Condition::In {
                    values: self.expr(),
                    span,
                }
            } else if self.eat("is") {
                Condition::Matches {
                    pattern: Pattern::Type(self.ty()),
                    is_negated,
                }
            } else {
                Condition::Value(self.expr())
            });
            if !self.eat(",") || self.at == before {
                break;
            }
        }
        if self.eat("if") {
            guard = Some(self.expr());
        }
        while !self.at("->") && !self.is_close() {
            self.skip_one();
        }
        self.expect("->");
        Entry {
            conditions: conditions.into(),
            guard,
            body: self.branch(),
            falls_through: false,
        }
    }

    fn try_catch(&mut self) -> ExprId {
        self.bump();
        let body = self.block();
        let mut catches = Vec::new();
        while self.at("catch") && self.is_at(1, "(") {
            self.bump();
            self.bump();
            self.annotations();
            let name = self.name().unwrap_or_default();
            let types = match self.eat(":") {
                true => Box::new([self.ty()]) as Box<[_]>,
                false => Box::default(),
            };
            self.eat(",");
            self.close(")");
            let body = self.block();
            catches.push(Catch { name, types, body });
        }
        let finally = match self.at("finally") && self.is_at(1, "{") {
            true => {
                self.bump();
                Some(self.block())
            }
            false => None,
        };
        self.b.expr(Expr::Try(Box::new(Try {
            resources: Box::default(),
            body,
            catches: catches.into(),
            finally,
        })))
    }

    /// `object : A(), B { .. }`.
    fn object(&mut self) -> ExprId {
        self.bump();
        let class = self.b.class(Class {
            kind: ClassKind::Anonymous,
            flags: Flags::INNER,
            ..Class::default()
        });
        self.class_rest(class, false);
        self.b.expr(Expr::Object(class))
    }

    /// `fun T.(a: A): B = c`.
    fn anonymous_function(&mut self) -> ExprId {
        self.bump();
        let mut receiver = None;
        if !self.at("(") || self.is_receiver_in_parentheses() {
            receiver = Some(match self.at("(") {
                true => self.ty(),
                false => self.user_type(),
            });
            self.eat("?");
            if !self.eat(".") {
                self.eat("?.");
            }
        }
        let mut parameters = Vec::new();
        if self.eat("(") {
            while !self.is_close() {
                self.modifiers();
                parameters.push(self.pattern());
                if !self.eat(",") {
                    break;
                }
            }
            self.close(")");
        }
        let result = self.eat(":").then(|| self.ty());
        let is_value = self.at("=");
        let body = match self.eat("=") {
            true => self.expr(),
            false => self.block(),
        };
        self.b.expr(Expr::Lambda(Box::new(Lambda {
            parameters: parameters.into(),
            has_parameters: true,
            body,
            function: Some(Box::new(AnonymousFunction {
                receiver,
                result,
                is_value,
            })),
        })))
    }

    fn is_receiver_in_parentheses(&self) -> bool {
        let end = self.scan_brackets(0);
        end.is_some_and(|end| {
            (self.is_at(end, ".") || self.is_at(end, "?.")) && self.is_at(end + 1, "(")
        })
    }
}

/// How Java calls a function, or the getter and the setter of a property.
fn java_names(modifiers: &Modifiers<'_>, name: &str, is_property: bool) -> Vec<Name> {
    let [own, getter, setter] = modifiers.jvm_names;
    if !is_property {
        return own.into_iter().map(Name::of).collect();
    }
    let rest = name.strip_prefix("is");
    let rest = rest.filter(|rest| rest.starts_with(|first: char| !first.is_ascii_lowercase()));
    let mut chars = name.chars();
    let first = chars.next().map(|first| first.to_ascii_uppercase());
    let capital = first.into_iter().chain(chars).collect::<String>();
    let getter = getter.map_or_else(
        || match rest {
            Some(_) => name.to_owned(),
            None => format!("get{capital}"),
        },
        str::to_owned,
    );
    let setter = setter.map_or_else(|| format!("set{}", rest.unwrap_or(&capital)), str::to_owned);
    vec![Name::of(&getter), Name::of(&setter)]
}

/// Types in parentheses, which can be the parameters of a function or one type.
struct TypeList(Vec<TypeId>);

impl TypeList {
    fn pop_only(self) -> Option<TypeId> {
        (self.0.len() == 1).then(|| self.0[0])
    }
}

impl From<TypeList> for Box<[TypeId]> {
    fn from(list: TypeList) -> Self {
        list.0.into()
    }
}

impl IntoIterator for TypeList {
    type Item = TypeId;
    type IntoIter = std::vec::IntoIter<TypeId>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

/// The type of a number.
fn number(text: &str) -> Literal {
    let is_hex = text.starts_with("0x") || text.starts_with("0X");
    let is_binary = text.starts_with("0b") || text.starts_with("0B");
    let digits = text.trim_end_matches(['L', 'u', 'U']);
    let value = || {
        let digits = digits.replace('_', "");
        match (is_hex, is_binary) {
            (true, _) => u64::from_str_radix(&digits[2..], 16),
            (_, true) => u64::from_str_radix(&digits[2..], 2),
            _ => digits.parse::<u64>(),
        }
    };
    if text.contains(['u', 'U']) {
        let is_small = value().is_ok_and(|value| value <= u64::from(u32::MAX));
        return match text.ends_with('L') || !is_small {
            true => Literal::UnsignedLong,
            false => Literal::Unsigned,
        };
    }
    Literal::Primitive(if text.ends_with('L') {
        Primitive::Long
    } else if !is_hex && text.ends_with(['f', 'F']) {
        Primitive::Float
    } else if !is_hex && text.contains(['.', 'e', 'E']) {
        Primitive::Double
    } else {
        // Numbers that do not fit into an `Int` are of type `Long`.
        match value() {
            Ok(value) if value <= i32::MAX as u64 => Primitive::Int,
            _ => Primitive::Long,
        }
    })
}
