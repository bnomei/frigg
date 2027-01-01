//! Reconstructs a [`Grammar`] from the static arrays, lexer functions and
//! `TSLanguage` initializer in Tree-sitter's generated `parser.c`.

use std::collections::HashMap;

use crate::Result;
use crate::lexer::{CharacterSet, Lexer, read_lexer};
use crate::token::{Token, Tokens};

/// Grammar data before table compression, using `TSLanguage` names and layouts from `parser.h`.
#[derive(Default)]
pub(crate) struct Grammar {
    /// The part of `tree_sitter_<function>` that names the grammar in C.
    pub(crate) function: String,
    pub(crate) name: Option<String>,
    /// Major, minor and patch.
    pub(crate) metadata: Option<[u8; 3]>,
    pub(crate) abi_version: u32,
    pub(crate) symbol_count: usize,
    pub(crate) alias_count: usize,
    pub(crate) token_count: usize,
    pub(crate) external_token_count: usize,
    pub(crate) state_count: usize,
    pub(crate) large_state_count: usize,
    pub(crate) production_id_count: usize,
    pub(crate) field_count: usize,
    pub(crate) max_alias_sequence_length: usize,
    pub(crate) max_reserved_word_set_size: usize,
    pub(crate) keyword_capture_token: u16,
    /// `large_state_count` rows of `symbol_count` values.
    pub(crate) parse_table: Vec<u16>,
    pub(crate) small_parse_table: Vec<u16>,
    pub(crate) small_parse_table_map: Vec<u32>,
    pub(crate) parse_actions: Vec<ParseAction>,
    pub(crate) symbol_names: Vec<String>,
    /// `field_names[0]` is `None`.
    pub(crate) field_names: Vec<Option<String>>,
    /// Index and length.
    pub(crate) field_map_slices: Vec<[u16; 2]>,
    pub(crate) field_map_entries: Vec<FieldMapEntry>,
    pub(crate) symbol_metadata: Vec<SymbolMetadata>,
    pub(crate) public_symbol_map: Vec<u16>,
    pub(crate) alias_map: Vec<u16>,
    pub(crate) alias_sequences: Vec<u16>,
    /// Lex state, external lex state and reserved word set.
    pub(crate) lex_modes: Vec<[u16; 3]>,
    pub(crate) external_states: Vec<bool>,
    pub(crate) external_symbol_map: Vec<u16>,
    pub(crate) primary_state_ids: Vec<u16>,
    pub(crate) reserved_words: Vec<u16>,
    pub(crate) supertype_symbols: Vec<u16>,
    pub(crate) supertype_map_slices: Vec<[u16; 2]>,
    pub(crate) supertype_map_entries: Vec<u16>,
    pub(crate) character_sets: Vec<CharacterSet>,
    pub(crate) lexer: Lexer,
    pub(crate) keyword_lexer: Option<Lexer>,
    pub(crate) has_scanner: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ParseAction {
    Header {
        count: u8,
        reusable: bool,
    },
    Shift {
        state: u16,
        extra: bool,
        repetition: bool,
    },
    Reduce {
        symbol: u16,
        child_count: u8,
        dynamic_precedence: i16,
        production_id: u16,
    },
    Accept,
    Recover,
}

#[derive(Clone, Copy, Default)]
pub(crate) struct FieldMapEntry {
    pub(crate) field_id: u16,
    pub(crate) child_index: u8,
    pub(crate) inherited: bool,
}

#[derive(Clone, Copy, Default)]
pub(crate) struct SymbolMetadata {
    pub(crate) visible: bool,
    pub(crate) named: bool,
    pub(crate) supertype: bool,
}

/// Enum members and `#define`d numbers.
pub(crate) type Constants<'a> = HashMap<&'a str, i64>;

impl Grammar {
    pub(crate) fn read(source: &str) -> Result<Self> {
        let mut reader = Reader {
            tokens: Tokens::new(source)?,
            constants: HashMap::from([
                ("ts_builtin_sym_end", 0),
                ("true", 1),
                ("false", 0),
                ("NULL", 0),
            ]),
            grammar: Self::default(),
        };
        reader.read()?;
        reader.grammar.check()?;
        Ok(reader.grammar)
    }

    /// Checks array lengths against declared counts and requires an external
    /// scanner exactly when the grammar declares external tokens.
    fn check(&self) -> Result<()> {
        let symbols = self.symbol_count + self.alias_count;
        let fielded_productions = match self.field_count {
            0 => 0,
            _ => self.production_id_count,
        };
        let lengths = [
            (
                "ts_parse_table",
                self.parse_table.len(),
                self.large_state_count * self.symbol_count,
            ),
            (
                "ts_small_parse_table_map",
                self.small_parse_table_map.len(),
                self.state_count - self.large_state_count,
            ),
            ("ts_symbol_names", self.symbol_names.len(), symbols),
            ("ts_symbol_map", self.public_symbol_map.len(), symbols),
            ("ts_symbol_metadata", self.symbol_metadata.len(), symbols),
            (
                "ts_field_map_slices",
                self.field_map_slices.len(),
                fielded_productions,
            ),
            (
                "ts_alias_sequences",
                self.alias_sequences.len(),
                self.production_id_count * self.max_alias_sequence_length,
            ),
            ("ts_lex_modes", self.lex_modes.len(), self.state_count),
            (
                "ts_primary_state_ids",
                self.primary_state_ids.len(),
                self.state_count,
            ),
            (
                "ts_external_scanner_symbol_map",
                self.external_symbol_map.len(),
                self.external_token_count,
            ),
        ];
        for (name, found, expected) in lengths {
            if found != expected {
                return Err(format!(
                    "`{name}` has {found} entries, but the counts ask for {expected}"
                ));
            }
        }
        if self.function.is_empty() {
            return Err("no `tree_sitter_<name>` function".into());
        }
        if self.has_scanner != (self.external_token_count > 0) {
            return Err("an external scanner without tokens, or tokens without a scanner".into());
        }
        Ok(())
    }
}

struct Reader<'a> {
    tokens: Tokens<'a>,
    constants: Constants<'a>,
    grammar: Grammar,
}

impl<'a> Reader<'a> {
    fn read(&mut self) -> Result<()> {
        while let Some(token) = self.tokens.next()? {
            match token {
                Token::Define(name, value) => {
                    self.constants.insert(name, value);
                }
                Token::Ident("enum") => self.enumeration()?,
                Token::Ident("static") => self.item()?,
                Token::Ident("TS_PUBLIC") => self.language()?,
                // Declarations of the external scanner and `extern "C"` blocks for C++.
                Token::Ident("extern") => {
                    self.tokens.next()?;
                    self.tokens.expect("{")?;
                }
                Token::Punct("}") => {}
                Token::Ident("void" | "bool" | "unsigned") => {
                    while !self.tokens.eat(";")? {
                        self.tokens.next()?;
                    }
                }
                other => return self.tokens.error(format!("unexpected {other:?}")),
            }
        }
        Ok(())
    }

    fn enumeration(&mut self) -> Result<()> {
        self.tokens.ident()?;
        self.tokens.expect("{")?;
        while !self.tokens.eat("}")? {
            let name = self.tokens.ident()?;
            self.tokens.expect("=")?;
            let value = self.number()?;
            self.constants.insert(name, value);
            self.tokens.expect(",")?;
        }
        self.tokens.expect(";")
    }

    /// A `static` array or lex function.
    fn item(&mut self) -> Result<()> {
        let mut name = "";
        let mut dimensions = Vec::new();
        loop {
            match self.tokens.next()? {
                Some(Token::Ident(word)) => name = word,
                Some(Token::Punct("*")) => {}
                Some(Token::Punct("[")) => {
                    let length = match self.tokens.is("]") {
                        true => None,
                        false => Some(self.index()?),
                    };
                    dimensions.push(length);
                    self.tokens.expect("]")?;
                }
                Some(Token::Punct("=")) => break,
                Some(Token::Punct("(")) => return self.lex_function(name),
                other => return self.tokens.error(format!("unexpected {other:?}")),
            }
        }
        self.array(name, &dimensions)?;
        self.tokens.expect(";")
    }

    fn lex_function(&mut self, name: &str) -> Result<()> {
        while !self.tokens.eat(")")? {
            self.tokens.next()?;
        }
        let lexer = read_lexer(
            &mut self.tokens,
            &self.constants,
            &self.grammar.character_sets,
        )?;
        match name {
            "ts_lex" => self.grammar.lexer = lexer,
            "ts_lex_keywords" => self.grammar.keyword_lexer = Some(lexer),
            _ => return self.tokens.error(format!("unknown function `{name}`")),
        }
        Ok(())
    }

    fn array(&mut self, name: &str, dimensions: &[Option<usize>]) -> Result<()> {
        if let Some(set) = name.contains("_character_set_").then(|| name.to_owned()) {
            let ranges = self.list(dimensions, |reader| {
                reader.tokens.expect("{")?;
                let start = reader.number()?;
                reader.tokens.expect(",")?;
                let end = reader.number()?;
                reader.tokens.expect("}")?;
                Ok([start as i32, end as i32])
            })?;
            self.grammar
                .character_sets
                .push(CharacterSet { name: set, ranges });
            return Ok(());
        }
        match name {
            "ts_parse_table" => self.grammar.parse_table = self.matrix(dimensions, Self::narrow)?,
            "ts_small_parse_table" => {
                self.grammar.small_parse_table = self.list(dimensions, Self::narrow)?;
            }
            "ts_small_parse_table_map" => {
                self.grammar.small_parse_table_map = self.list(dimensions, Self::narrow)?;
            }
            "ts_parse_actions" => {
                self.grammar.parse_actions = self.parse_actions()?;
            }
            "ts_symbol_names" => {
                let names = self.list(dimensions, Self::string)?;
                match names.into_iter().collect() {
                    Some(names) => self.grammar.symbol_names = names,
                    None => return self.tokens.error("a symbol without a name"),
                }
            }
            "ts_field_names" => self.grammar.field_names = self.list(dimensions, Self::string)?,
            "ts_field_map_slices" => {
                self.grammar.field_map_slices = self.list(dimensions, Self::map_slice)?;
            }
            "ts_field_map_entries" => {
                self.grammar.field_map_entries = self.list(dimensions, Self::field_map_entry)?;
            }
            "ts_symbol_metadata" => {
                self.grammar.symbol_metadata = self.list(dimensions, Self::symbol_metadata)?;
            }
            "ts_symbol_map" => {
                self.grammar.public_symbol_map = self.list(dimensions, Self::narrow)?;
            }
            "ts_non_terminal_alias_map" => {
                self.grammar.alias_map = self.list(dimensions, Self::narrow)?;
            }
            "ts_alias_sequences" => {
                self.grammar.alias_sequences = self.matrix(dimensions, Self::narrow)?;
            }
            "ts_lex_modes" => self.grammar.lex_modes = self.list(dimensions, Self::lex_mode)?,
            "ts_external_scanner_states" => {
                self.grammar.external_states = self.matrix(dimensions, Self::flag)?;
            }
            "ts_external_scanner_symbol_map" => {
                self.grammar.external_symbol_map = self.list(dimensions, Self::narrow)?;
            }
            "ts_primary_state_ids" => {
                self.grammar.primary_state_ids = self.list(dimensions, Self::narrow)?;
            }
            "ts_reserved_words" => {
                self.grammar.reserved_words = self.matrix(dimensions, Self::narrow)?;
            }
            "ts_supertype_symbols" => {
                self.grammar.supertype_symbols = self.list(dimensions, Self::narrow)?;
            }
            "ts_supertype_map_slices" => {
                self.grammar.supertype_map_slices = self.list(dimensions, Self::map_slice)?;
            }
            "ts_supertype_map_entries" => {
                self.grammar.supertype_map_entries = self.list(dimensions, Self::narrow)?;
            }
            _ => return self.tokens.error(format!("unknown array `{name}`")),
        }
        Ok(())
    }

    /// C array initializers resume sequentially after `[index] = value` and zero-fill gaps.
    fn list<T: Clone + Default>(
        &mut self,
        dimensions: &[Option<usize>],
        mut value: impl FnMut(&mut Self) -> Result<T>,
    ) -> Result<Vec<T>> {
        let &[length] = dimensions else {
            return self.tokens.error("expected an array with one dimension");
        };
        let mut values = vec![T::default(); length.unwrap_or(0)];
        let mut at = 0;
        self.tokens.expect("{")?;
        while !self.tokens.eat("}")? {
            if self.tokens.eat("[")? {
                at = self.index()?;
                self.tokens.expect("]")?;
                self.tokens.expect("=")?;
            }
            let value = value(self)?;
            if at >= values.len() {
                if length.is_some() {
                    return self.tokens.error(format!("index {at} is out of range"));
                }
                values.resize(at + 1, T::default());
            }
            values[at] = value;
            at += 1;
            if !self.tokens.eat(",")? && !self.tokens.is("}") {
                return self.tokens.error("expected `,` or `}`");
            }
        }
        Ok(values)
    }

    /// The rows of an array with two dimensions, one after the other.
    fn matrix<T: Clone + Default>(
        &mut self,
        dimensions: &[Option<usize>],
        mut value: impl FnMut(&mut Self) -> Result<T>,
    ) -> Result<Vec<T>> {
        let &[Some(rows), Some(columns)] = dimensions else {
            return self.tokens.error("expected an array with two dimensions");
        };
        let empty = vec![T::default(); columns];
        let mut values = Vec::with_capacity(rows * columns);
        let mut at = 0;
        self.tokens.expect("{")?;
        while !self.tokens.eat("}")? {
            if self.tokens.eat("[")? {
                let row = self.index()?;
                if row < at || row >= rows {
                    return self.tokens.error(format!("row {row} is out of order"));
                }
                at = row;
                self.tokens.expect("]")?;
                self.tokens.expect("=")?;
            }
            while values.len() < at * columns {
                values.extend_from_slice(&empty);
            }
            values.extend(self.list(&[Some(columns)], &mut value)?);
            at += 1;
            if !self.tokens.eat(",")? && !self.tokens.is("}") {
                return self.tokens.error("expected `,` or `}`");
            }
        }
        values.resize(rows * columns, T::default());
        Ok(values)
    }

    fn parse_actions(&mut self) -> Result<Vec<ParseAction>> {
        let mut actions = Vec::new();
        self.tokens.expect("{")?;
        while !self.tokens.eat("}")? {
            if self.tokens.eat("[")? {
                let index = self.index()?;
                if index != actions.len() {
                    let expected = actions.len();
                    return self
                        .tokens
                        .error(format!("action {index} where {expected} was expected"));
                }
                self.tokens.expect("]")?;
                self.tokens.expect("=")?;
                self.tokens.expect("{")?;
                self.tokens.expect(".")?;
                self.tokens.expect_ident("entry")?;
                self.tokens.expect("=")?;
                let [count, reusable] = self.fields(["count", "reusable"])?;
                self.tokens.expect("}")?;
                actions.push(ParseAction::Header {
                    count: self.fit(count)?,
                    reusable: reusable != 0,
                });
            } else {
                let action = self.parse_action()?;
                actions.push(action);
            }
            self.tokens.expect(",")?;
        }
        Ok(actions)
    }

    fn parse_action(&mut self) -> Result<ParseAction> {
        let name = self.tokens.ident()?;
        let mut arguments = Vec::new();
        self.tokens.expect("(")?;
        while !self.tokens.eat(")")? {
            arguments.push(self.number()?);
            if !self.tokens.eat(",")? && !self.tokens.is(")") {
                return self.tokens.error("expected `,` or `)`");
            }
        }
        Ok(match (name, arguments.as_slice()) {
            ("SHIFT" | "SHIFT_REPEAT", &[state]) => ParseAction::Shift {
                state: self.fit(state)?,
                extra: false,
                repetition: name == "SHIFT_REPEAT",
            },
            ("SHIFT_EXTRA", []) => ParseAction::Shift {
                state: 0,
                extra: true,
                repetition: false,
            },
            ("REDUCE", &[symbol, child_count, dynamic_precedence, production_id]) => {
                ParseAction::Reduce {
                    symbol: self.fit(symbol)?,
                    child_count: self.fit(child_count)?,
                    dynamic_precedence: self.fit(dynamic_precedence)?,
                    production_id: self.fit(production_id)?,
                }
            }
            ("ACCEPT_INPUT", []) => ParseAction::Accept,
            ("RECOVER", []) => ParseAction::Recover,
            _ => {
                return self
                    .tokens
                    .error(format!("unknown action `{name}` with {arguments:?}"));
            }
        })
    }

    /// The `TS_PUBLIC` lines and the function that returns the language.
    fn language(&mut self) -> Result<()> {
        for word in ["const", "TSLanguage"] {
            self.tokens.expect_ident(word)?;
        }
        self.tokens.expect("*")?;
        let function = self.tokens.ident()?;
        match function.strip_prefix("tree_sitter_") {
            Some(name) => self.grammar.function = name.to_owned(),
            None => return self.tokens.error(format!("unknown function `{function}`")),
        }
        self.tokens.expect("(")?;
        if !self.tokens.eat(")")? {
            self.tokens.expect_ident("void")?;
            self.tokens.expect(")")?;
        }
        self.tokens.expect("{")?;
        for word in ["static", "const", "TSLanguage", "language"] {
            self.tokens.expect_ident(word)?;
        }
        self.tokens.expect("=")?;
        self.tokens.expect("{")?;
        while !self.tokens.eat("}")? {
            self.tokens.expect(".")?;
            let field = self.tokens.ident()?;
            self.tokens.expect("=")?;
            self.language_field(field)?;
            self.tokens.expect(",")?;
        }
        self.tokens.expect(";")?;
        self.tokens.expect_ident("return")?;
        self.tokens.expect("&")?;
        self.tokens.expect_ident("language")?;
        self.tokens.expect(";")?;
        self.tokens.expect("}")
    }

    fn language_field(&mut self, field: &str) -> Result<()> {
        match field {
            "version" | "abi_version" => {
                let version = self.number()?;
                self.grammar.abi_version = self.fit(version)?;
            }
            "symbol_count" => self.grammar.symbol_count = self.index()?,
            "alias_count" => self.grammar.alias_count = self.index()?,
            "token_count" => self.grammar.token_count = self.index()?,
            "external_token_count" => self.grammar.external_token_count = self.index()?,
            "state_count" => self.grammar.state_count = self.index()?,
            "large_state_count" => self.grammar.large_state_count = self.index()?,
            "production_id_count" => self.grammar.production_id_count = self.index()?,
            "field_count" => self.grammar.field_count = self.index()?,
            "supertype_count" => {
                let count = self.index()?;
                if count != self.grammar.supertype_symbols.len() {
                    return self.tokens.error("`supertype_count` is wrong");
                }
            }
            "max_alias_sequence_length" => {
                self.grammar.max_alias_sequence_length = self.index()?;
            }
            "max_reserved_word_set_size" => {
                self.grammar.max_reserved_word_set_size = self.index()?;
            }
            "keyword_capture_token" => self.grammar.keyword_capture_token = self.narrow()?,
            "name" => self.grammar.name = self.string()?,
            "metadata" => {
                let version = self.fields(["major_version", "minor_version", "patch_version"])?;
                let [major, minor, patch] = version;
                self.grammar.metadata =
                    Some([self.fit(major)?, self.fit(minor)?, self.fit(patch)?]);
            }
            "external_scanner" => {
                // Keep the validity rows and symbol map from the static arrays.
                // The grammar crate supplies the Rust callbacks when decoding the blob.
                self.grammar.has_scanner = true;
                self.tokens.expect("{")?;
                while !self.tokens.eat("}")? {
                    self.tokens.next()?;
                }
            }
            // Validate references against the generated names used to parse each definition.
            "parse_table" => self.pointer(&["&", "ts_parse_table", "0", "0"])?,
            "small_parse_table" => self.pointer(&["ts_small_parse_table"])?,
            "small_parse_table_map" => self.pointer(&["ts_small_parse_table_map"])?,
            "parse_actions" => self.pointer(&["ts_parse_actions"])?,
            "symbol_names" => self.pointer(&["ts_symbol_names"])?,
            "field_names" => self.pointer(&["ts_field_names"])?,
            "field_map_slices" => self.pointer(&["ts_field_map_slices"])?,
            "field_map_entries" => self.pointer(&["ts_field_map_entries"])?,
            "symbol_metadata" => self.pointer(&["ts_symbol_metadata"])?,
            "public_symbol_map" => self.pointer(&["ts_symbol_map"])?,
            "alias_map" => self.pointer(&["ts_non_terminal_alias_map"])?,
            "alias_sequences" => self.pointer(&["&", "ts_alias_sequences", "0", "0"])?,
            "lex_modes" => self.pointer(&["ts_lex_modes"])?,
            "lex_fn" => self.pointer(&["ts_lex"])?,
            "keyword_lex_fn" => self.pointer(&["ts_lex_keywords"])?,
            "primary_state_ids" => self.pointer(&["ts_primary_state_ids"])?,
            "reserved_words" => self.pointer(&["&", "ts_reserved_words", "0", "0"])?,
            "supertype_symbols" => self.pointer(&["ts_supertype_symbols"])?,
            "supertype_map_slices" => self.pointer(&["ts_supertype_map_slices"])?,
            "supertype_map_entries" => self.pointer(&["ts_supertype_map_entries"])?,
            _ => {
                return self
                    .tokens
                    .error(format!("unknown language field `{field}`"));
            }
        }
        Ok(())
    }

    /// `name` or `&name[0][0]`, after an optional `(const void*)`.
    fn pointer(&mut self, expected: &[&str]) -> Result<()> {
        if self.tokens.eat("(")? {
            while !self.tokens.eat(")")? {
                self.tokens.next()?;
            }
        }
        let mut found = Vec::new();
        while !self.tokens.is(",") {
            match self.tokens.next()? {
                Some(Token::Ident(name)) => found.push(name.to_owned()),
                Some(Token::Number(number)) => found.push(number.to_string()),
                Some(Token::Punct("&")) => found.push("&".to_owned()),
                Some(Token::Punct("[" | "]")) => {}
                other => return self.tokens.error(format!("unexpected {other:?}")),
            }
        }
        if found == expected {
            return Ok(());
        }
        self.tokens
            .error(format!("expected {expected:?}, found {found:?}"))
    }

    /// A number, a constant or one of the index macros in `parser.h`.
    fn number(&mut self) -> Result<i64> {
        if self.tokens.eat("-")? {
            return Ok(-self.number()?);
        }
        match self.tokens.next()? {
            Some(Token::Number(value)) => Ok(value),
            Some(Token::Ident(name @ ("STATE" | "ACTIONS" | "SMALL_STATE"))) => {
                self.tokens.expect("(")?;
                let value = self.number()?;
                self.tokens.expect(")")?;
                match (name, self.constants.get("LARGE_STATE_COUNT")) {
                    ("SMALL_STATE", Some(large)) => Ok(value - large),
                    ("SMALL_STATE", None) => self.tokens.error("no LARGE_STATE_COUNT"),
                    _ => Ok(value),
                }
            }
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

    fn narrow<T: TryFrom<i64>>(&mut self) -> Result<T> {
        let value = self.number()?;
        self.fit(value)
    }

    fn index(&mut self) -> Result<usize> {
        self.narrow()
    }

    fn flag(&mut self) -> Result<bool> {
        Ok(self.number()? != 0)
    }

    fn string(&mut self) -> Result<Option<String>> {
        match self.tokens.next()? {
            Some(Token::String(text)) => Ok(Some(text)),
            Some(Token::Ident("NULL")) => Ok(None),
            other => self
                .tokens
                .error(format!("expected a string, found {other:?}")),
        }
    }

    /// `{.a = 1, .b = 2}` in any order. A field that is not listed is zero.
    fn fields<const N: usize>(&mut self, names: [&str; N]) -> Result<[i64; N]> {
        let mut values = [0; N];
        self.tokens.expect("{")?;
        while !self.tokens.eat("}")? {
            self.tokens.expect(".")?;
            let field = self.tokens.ident()?;
            let Some(at) = names.iter().position(|name| *name == field) else {
                return self.tokens.error(format!("unknown field `{field}`"));
            };
            self.tokens.expect("=")?;
            values[at] = self.number()?;
            if !self.tokens.eat(",")? && !self.tokens.is("}") {
                return self.tokens.error("expected `,` or `}`");
            }
        }
        Ok(values)
    }

    fn map_slice(&mut self) -> Result<[u16; 2]> {
        let [index, length] = self.fields(["index", "length"])?;
        Ok([self.fit(index)?, self.fit(length)?])
    }

    fn field_map_entry(&mut self) -> Result<FieldMapEntry> {
        self.tokens.expect("{")?;
        let field_id = self.narrow()?;
        self.tokens.expect(",")?;
        let child_index = self.narrow()?;
        let mut inherited = false;
        if self.tokens.eat(",")? {
            self.tokens.expect(".")?;
            self.tokens.expect_ident("inherited")?;
            self.tokens.expect("=")?;
            inherited = self.flag()?;
        }
        self.tokens.expect("}")?;
        Ok(FieldMapEntry {
            field_id,
            child_index,
            inherited,
        })
    }

    fn symbol_metadata(&mut self) -> Result<SymbolMetadata> {
        let [visible, named, supertype] = self.fields(["visible", "named", "supertype"])?;
        Ok(SymbolMetadata {
            visible: visible != 0,
            named: named != 0,
            supertype: supertype != 0,
        })
    }

    /// `{0}`, `{.lex_state = 1, ...}` or `{(TSStateId)(-1)}` for a state that never lexes.
    fn lex_mode(&mut self) -> Result<[u16; 3]> {
        self.tokens.expect("{")?;
        if self.tokens.eat("(")? {
            self.tokens.expect_ident("TSStateId")?;
            self.tokens.expect(")")?;
            self.tokens.expect("(")?;
            let state = self.number()?;
            self.tokens.expect(")")?;
            self.tokens.eat(",")?;
            self.tokens.expect("}")?;
            if state != -1 {
                return self.tokens.error(format!("lex state {state}"));
            }
            return Ok([u16::MAX, 0, 0]);
        }
        let mut mode = [0; 3];
        while !self.tokens.eat("}")? {
            if let Some(Token::Number(_)) = self.tokens.peek() {
                mode[0] = self.narrow()?;
            } else {
                self.tokens.expect(".")?;
                let field = self.tokens.ident()?;
                self.tokens.expect("=")?;
                let value = self.narrow()?;
                match field {
                    "lex_state" => mode[0] = value,
                    "external_lex_state" => mode[1] = value,
                    "reserved_word_set_id" => mode[2] = value,
                    _ => return self.tokens.error(format!("unknown field `{field}`")),
                }
            }
            if !self.tokens.eat(",")? && !self.tokens.is("}") {
                return self.tokens.error("expected `,` or `}`");
            }
        }
        Ok(mode)
    }
}
