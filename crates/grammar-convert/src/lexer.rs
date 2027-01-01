//! Extracts ordered transition rules from Tree-sitter's generated `ts_lex` and
//! `ts_lex_keywords` functions. Each transition must target a defined `case`.

use crate::Result;
use crate::grammar::Constants;
use crate::token::{Token, Tokens};

/// Sorted, disjoint, inclusive ranges of characters that lex states share.
pub(crate) struct CharacterSet {
    pub(crate) name: String,
    pub(crate) ranges: Vec<[i32; 2]>,
}

/// One lex function. `states[i]` is `None` when the function has no `case i`.
#[derive(Default)]
pub(crate) struct Lexer {
    pub(crate) states: Vec<Option<LexState>>,
}

/// One lexer `case`. Acceptance precedes the first matching transition; no match ends lexing.
#[derive(Default)]
pub(crate) struct LexState {
    pub(crate) accept: Option<u16>,
    pub(crate) transitions: Vec<Transition>,
}

pub(crate) struct Transition {
    pub(crate) condition: Condition,
    pub(crate) state: u16,
    /// The character is blank space before the token (C's `SKIP`).
    pub(crate) skip: bool,
}

/// A condition on the next character and on the end of the input, where the character is 0.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Condition {
    Eof,
    NotEof,
    /// The character is in this inclusive range.
    In(i32, i32),
    /// The character is not in this inclusive range.
    NotIn(i32, i32),
    /// The character is in the character set with this index.
    Set(usize),
    All(Vec<Self>),
    Any(Vec<Self>),
}

pub(crate) fn read_lexer<'a>(
    tokens: &mut Tokens<'a>,
    constants: &Constants<'a>,
    sets: &[CharacterSet],
) -> Result<Lexer> {
    let mut reader = Reader {
        tokens,
        constants,
        sets,
    };
    reader.lexer()
}

struct Reader<'r, 'a> {
    tokens: &'r mut Tokens<'a>,
    constants: &'r Constants<'a>,
    sets: &'r [CharacterSet],
}

impl Reader<'_, '_> {
    fn lexer(&mut self) -> Result<Lexer> {
        let mut lexer = Lexer::default();
        self.tokens.expect("{")?;
        self.tokens.expect_ident("START_LEXER")?;
        for punct in ["(", ")", ";"] {
            self.tokens.expect(punct)?;
        }
        self.tokens.expect_ident("eof")?;
        self.tokens.expect("=")?;
        self.tokens.expect_ident("lexer")?;
        self.tokens.expect("->")?;
        self.tokens.expect_ident("eof")?;
        self.tokens.expect("(")?;
        self.tokens.expect_ident("lexer")?;
        self.tokens.expect(")")?;
        self.tokens.expect(";")?;
        self.tokens.expect_ident("switch")?;
        self.tokens.expect("(")?;
        self.tokens.expect_ident("state")?;
        self.tokens.expect(")")?;
        self.tokens.expect("{")?;
        loop {
            match self.tokens.ident()? {
                "case" => {
                    let index = self.number()? as usize;
                    self.tokens.expect(":")?;
                    let state = self.state()?;
                    if lexer.states.len() <= index {
                        lexer.states.resize_with(index + 1, || None);
                    }
                    lexer.states[index] = Some(state);
                }
                "default" => break,
                other => return self.tokens.error(format!("unexpected `{other}`")),
            }
        }
        self.tokens.expect(":")?;
        self.tokens.expect_ident("return")?;
        self.tokens.expect_ident("false")?;
        self.tokens.expect(";")?;
        self.tokens.expect("}")?;
        self.tokens.expect("}")?;
        for state in lexer.states.iter().flatten() {
            for transition in &state.transitions {
                let target = lexer.states.get(usize::from(transition.state));
                if target.is_none_or(Option::is_none) {
                    return Err(format!("no lex state {}", transition.state));
                }
            }
        }
        Ok(lexer)
    }

    fn state(&mut self) -> Result<LexState> {
        let mut state = LexState::default();
        loop {
            match self.tokens.ident()? {
                "ACCEPT_TOKEN" => {
                    if state.accept.is_some() || !state.transitions.is_empty() {
                        return self.tokens.error("a token is accepted after a transition");
                    }
                    self.tokens.expect("(")?;
                    let symbol = self.number()?;
                    self.tokens.expect(")")?;
                    self.tokens.expect(";")?;
                    state.accept = Some(self.fit(symbol)?);
                }
                "ADVANCE_MAP" => {
                    self.tokens.expect("(")?;
                    while !self.tokens.eat(")")? {
                        // C stores the characters of the map in 16 bits.
                        let character = self.number()?;
                        let character = i32::from(self.fit::<u16>(character)?);
                        self.tokens.expect(",")?;
                        let target = self.number()?;
                        state.transitions.push(Transition {
                            condition: Condition::In(character, character),
                            state: self.fit(target)?,
                            skip: false,
                        });
                        if !self.tokens.eat(",")? && !self.tokens.is(")") {
                            return self.tokens.error("expected `,` or `)`");
                        }
                    }
                    self.tokens.expect(";")?;
                }
                "if" => {
                    self.tokens.expect("(")?;
                    let condition = self.any()?;
                    self.tokens.expect(")")?;
                    let skip = match self.tokens.ident()? {
                        "ADVANCE" => false,
                        "SKIP" => true,
                        other => return self.tokens.error(format!("unexpected `{other}`")),
                    };
                    self.tokens.expect("(")?;
                    let target = self.number()?;
                    self.tokens.expect(")")?;
                    self.tokens.expect(";")?;
                    state.transitions.push(Transition {
                        condition,
                        state: self.fit(target)?,
                        skip,
                    });
                }
                "END_STATE" => {
                    for punct in ["(", ")", ";"] {
                        self.tokens.expect(punct)?;
                    }
                    return Ok(state);
                }
                other => return self.tokens.error(format!("unexpected `{other}`")),
            }
        }
    }

    fn any(&mut self) -> Result<Condition> {
        let mut terms = vec![self.all()?];
        while self.tokens.eat("||")? {
            terms.push(self.all()?);
        }
        Ok(match terms.len() {
            1 => terms.remove(0),
            _ => Condition::Any(terms),
        })
    }

    fn all(&mut self) -> Result<Condition> {
        let mut terms = vec![self.term()?];
        while self.tokens.eat("&&")? {
            let term = self.term()?;
            // `a <= lookahead && lookahead <= b` is one range.
            match (terms.last_mut(), &term) {
                (Some(Condition::In(_, end @ i32::MAX)), Condition::In(i32::MIN, last)) => {
                    *end = *last;
                }
                _ => terms.push(term),
            }
        }
        Ok(match terms.len() {
            1 => terms.remove(0),
            _ => Condition::All(terms),
        })
    }

    fn term(&mut self) -> Result<Condition> {
        if self.tokens.eat("(")? {
            let condition = self.any()?;
            self.tokens.expect(")")?;
            // `(lookahead < a || b < lookahead)` is everything outside one range.
            return Ok(match &condition {
                Condition::Any(terms) => match terms.as_slice() {
                    [
                        Condition::In(i32::MIN, below),
                        Condition::In(above, i32::MAX),
                    ] if below < above => Condition::NotIn(below + 1, above - 1),
                    _ => condition,
                },
                _ => condition,
            });
        }
        if self.tokens.eat("!")? {
            self.tokens.expect_ident("eof")?;
            return Ok(Condition::NotEof);
        }
        match self.tokens.peek() {
            Some(Token::Ident("eof")) => {
                self.tokens.next()?;
                Ok(Condition::Eof)
            }
            Some(Token::Ident("set_contains")) => {
                self.tokens.next()?;
                self.tokens.expect("(")?;
                let name = self.tokens.ident()?;
                self.tokens.expect(",")?;
                let length = self.number()?;
                self.tokens.expect(",")?;
                self.tokens.expect_ident("lookahead")?;
                self.tokens.expect(")")?;
                let set = self.sets.iter().position(|set| set.name == name);
                match set {
                    Some(set) if self.sets[set].ranges.len() as i64 == length => {
                        Ok(Condition::Set(set))
                    }
                    _ => self.tokens.error(format!("no set `{name}` of {length}")),
                }
            }
            Some(Token::Ident("lookahead")) => {
                self.tokens.next()?;
                let operator = self.operator()?;
                let value = self.character()?;
                Ok(match operator {
                    "==" => Condition::In(value, value),
                    "!=" => Condition::NotIn(value, value),
                    "<" => Condition::In(i32::MIN, value - 1),
                    "<=" => Condition::In(i32::MIN, value),
                    ">" => Condition::In(value + 1, i32::MAX),
                    _ => Condition::In(value, i32::MAX),
                })
            }
            _ => {
                let value = self.character()?;
                let operator = self.operator()?;
                self.tokens.expect_ident("lookahead")?;
                match operator {
                    "<" => Ok(Condition::In(value + 1, i32::MAX)),
                    "<=" => Ok(Condition::In(value, i32::MAX)),
                    _ => self.tokens.error(format!("unexpected `{operator}`")),
                }
            }
        }
    }

    fn operator(&mut self) -> Result<&'static str> {
        match self.tokens.next()? {
            Some(Token::Punct(operator @ ("==" | "!=" | "<" | "<=" | ">" | ">="))) => Ok(operator),
            other => self
                .tokens
                .error(format!("expected a comparison, found {other:?}")),
        }
    }

    fn character(&mut self) -> Result<i32> {
        match self.number()? {
            value @ 0..=0x10ffff => Ok(value as i32),
            value => self.tokens.error(format!("{value} is not a character")),
        }
    }

    fn number(&mut self) -> Result<i64> {
        match self.tokens.next()? {
            Some(Token::Number(value)) => Ok(value),
            Some(Token::Ident(name)) => match self.constants.get(name) {
                Some(value) => Ok(*value),
                None => self.tokens.error(format!("unknown name `{name}`")),
            },
            other => self
                .tokens
                .error(format!("expected a number, found {other:?}")),
        }
    }

    fn fit<T: TryFrom<i64>>(&self, value: i64) -> Result<T> {
        match value.try_into() {
            Ok(value) => Ok(value),
            Err(_) => self.tokens.error(format!("{value} does not fit its type")),
        }
    }
}
