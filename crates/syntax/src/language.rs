//! Lookups in the tables of a grammar (`language.c`).

use frigg_syntax_tables::{
    BUILTIN_SYM_END, BUILTIN_SYM_ERROR, FieldId, FieldMapEntry, LanguageFn, LanguageTables,
    LexMode, ParseAction, StateId, Symbol, SymbolMetadata, Table,
};

use crate::arena::{NAMED, VISIBLE};
use crate::tree::SYMBOL_BITS;

/// The hidden node that holds skipped tokens while the parser recovers from an error.
pub(crate) const BUILTIN_SYM_ERROR_REPEAT: Symbol = BUILTIN_SYM_ERROR - 1;

pub(crate) const ERROR_STATE: StateId = 0;
pub(crate) const ERROR_COST_PER_RECOVERY: u32 = 500;
pub(crate) const ERROR_COST_PER_MISSING_TREE: u32 = 110;
pub(crate) const ERROR_COST_PER_SKIPPED_TREE: u32 = 100;
pub(crate) const ERROR_COST_PER_SKIPPED_LINE: u32 = 30;
pub(crate) const ERROR_COST_PER_SKIPPED_CHAR: u32 = 1;

const LANGUAGE_VERSION_WITH_RESERVED_WORDS: u32 = 15;

/// A grammar. It comes from a grammar crate and lives as long as the process.
#[derive(Clone, Copy)]
pub struct Language {
    pub(crate) tables: &'static LanguageTables,
}

impl From<LanguageFn> for Language {
    fn from(language: LanguageFn) -> Self {
        Self::new(language)
    }
}

impl std::fmt::Debug for Language {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Language").field(&self.tables.name).finish()
    }
}

impl PartialEq for Language {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self.tables, other.tables)
    }
}

impl Eq for Language {}

impl std::hash::Hash for Language {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        std::ptr::hash(self.tables, state);
    }
}

impl Language {
    #[must_use]
    pub fn new(language: LanguageFn) -> Self {
        Self {
            tables: language.tables(),
        }
    }
}

fn is_error_symbol(symbol: Symbol) -> bool {
    symbol >= BUILTIN_SYM_ERROR_REPEAT
}

/// The number of symbols, with the names that only aliases have.
pub(crate) fn symbol_count(language: &LanguageTables) -> usize {
    (language.symbol_count + language.alias_count) as usize
}

/// The entry of the parse table: the place of an action list for a token, and the next state for
/// any other symbol. 0 means that the symbol cannot follow.
#[inline]
pub(crate) fn lookup(language: &LanguageTables, state: StateId, symbol: Symbol) -> u16 {
    let Some(small_state) = u32::from(state).checked_sub(language.large_state_count) else {
        return language
            .parse_table
            .get(usize::from(state), usize::from(symbol));
    };
    let data = language.small_parse_table;
    let mut index = language.small_parse_table_map.get(small_state as usize) as usize;
    let groups = data.get(index);
    index += 1;
    for _ in 0..groups {
        let value = data.get(index);
        let end = index + 2 + usize::from(data.get(index + 1));
        if data
            .slice(index + 2..end)
            .iter()
            .any(|other| other == symbol)
        {
            return value;
        }
        index = end;
    }
    0
}

/// The actions for a token, and whether another state with these actions can reuse it.
#[derive(Clone, Copy)]
pub(crate) struct TableEntry {
    pub(crate) actions: Table<ParseAction>,
    pub(crate) is_reusable: bool,
}

/// The parse table of a grammar, and the entries of it that a parser read last.
///
/// The table is compressed, so finding an entry takes longer than all that the parser does with it,
/// and most of a file uses the same few hundred entries. Each entry has one place in the cache, which
/// it shares with others.
pub(crate) struct ParseTable {
    language: &'static LanguageTables,
    /// The entries in the lower half of each number, and what tells their states and symbols apart in
    /// the upper half.
    cache: Box<[u32; Self::PLACES]>,
}

impl ParseTable {
    /// A state has 16 bits, and a symbol as many as [`crate::tree`] allows.
    const KEY_BITS: u32 = 16 + SYMBOL_BITS;
    const PLACE_BITS: u32 = 13;
    const PLACES: usize = 1 << Self::PLACE_BITS;
    const TAG_BITS: u32 = Self::KEY_BITS - Self::PLACE_BITS;

    pub(crate) fn new(language: &'static LanguageTables) -> Self {
        Self {
            language,
            // No tag has all bits.
            cache: Box::new([u32::MAX; Self::PLACES]),
        }
    }

    /// The same as [`lookup`], but errors have no entry.
    #[inline]
    fn lookup(&mut self, state: StateId, symbol: Symbol) -> u16 {
        if is_error_symbol(symbol) {
            return 0;
        }
        // The factor is odd, so no two keys have the same product.
        let key = u32::from(state) << SYMBOL_BITS | u32::from(symbol);
        let product = key.wrapping_mul(0x9e37_79b1) & ((1 << Self::KEY_BITS) - 1);
        let tag = product & ((1 << Self::TAG_BITS) - 1);
        let slot = &mut self.cache[(product >> Self::TAG_BITS) as usize];
        if *slot >> 16 != tag {
            *slot = tag << 16 | u32::from(lookup(self.language, state, symbol));
        }
        *slot as u16
    }

    #[inline]
    pub(crate) fn entry(&mut self, state: StateId, symbol: Symbol) -> TableEntry {
        let (is_reusable, actions) = self
            .language
            .action_list(usize::from(self.lookup(state, symbol)));
        TableEntry {
            actions,
            is_reusable,
        }
    }

    pub(crate) fn has_actions(&mut self, state: StateId, symbol: Symbol) -> bool {
        self.lookup(state, symbol) != 0
    }

    pub(crate) fn has_reduce_action(&mut self, state: StateId, symbol: Symbol) -> bool {
        let first = self.entry(state, symbol).actions.first();
        matches!(first, Some(ParseAction::Reduce { .. }))
    }

    #[inline]
    pub(crate) fn next_state(&mut self, state: StateId, symbol: Symbol) -> StateId {
        if u32::from(symbol) < self.language.token_count {
            state_after(state, self.entry(state, symbol).actions)
        } else {
            self.lookup(state, symbol)
        }
    }
}

/// The state after a token with these actions, or 0 if they do not shift it.
pub(crate) fn state_after(state: StateId, actions: Table<ParseAction>) -> StateId {
    match actions.last() {
        Some(ParseAction::Shift { extra: true, .. }) => state,
        Some(ParseAction::Shift { state, .. }) => state,
        _ => 0,
    }
}

/// Calls `visit` with each symbol that can follow in `state`, in the order of the parse table, and
/// with its entry.
pub(crate) fn for_each_lookahead(
    language: &LanguageTables,
    state: StateId,
    mut visit: impl FnMut(Symbol, u16),
) {
    let Some(small_state) = u32::from(state).checked_sub(language.large_state_count) else {
        for symbol in 0..language.symbol_count as Symbol {
            let value = lookup(language, state, symbol);
            if value != 0 {
                visit(symbol, value);
            }
        }
        return;
    };
    let data = language.small_parse_table;
    let mut index = language.small_parse_table_map.get(small_state as usize) as usize;
    let groups = data.get(index);
    index += 1;
    for _ in 0..groups {
        let value = data.get(index);
        let end = index + 2 + usize::from(data.get(index + 1));
        for symbol in data.slice(index + 2..end).iter() {
            visit(symbol, value);
        }
        index = end;
    }
}

/// Lists the tokens that can follow in `state` by their symbols, with their entries. The end of the
/// file is not one of them. This takes less time than a [`lookup`] for each token of the grammar.
pub(crate) fn valid_tokens(
    language: &LanguageTables,
    state: StateId,
    tokens: &mut Vec<(Symbol, u16)>,
) {
    tokens.clear();
    for_each_lookahead(language, state, |symbol, entry| {
        if symbol != BUILTIN_SYM_END && u32::from(symbol) < language.token_count {
            tokens.push((symbol, entry));
        }
    });
    tokens.sort_unstable();
}

#[inline]
pub(crate) fn lex_mode(language: &LanguageTables, state: StateId) -> LexMode {
    language.lex_modes.get(usize::from(state))
}

pub(crate) fn is_reserved_word(language: &LanguageTables, state: StateId, symbol: Symbol) -> bool {
    let set = usize::from(lex_mode(language, state).reserved_word_set_id);
    let size = usize::from(language.max_reserved_word_set_size);
    set != 0
        && language.reserved_words[set * size..][..size]
            .iter()
            .take_while(|&&word| word != 0)
            .any(|&word| word == symbol)
}

pub(crate) fn symbol_metadata(language: &LanguageTables, symbol: Symbol) -> SymbolMetadata {
    match symbol {
        BUILTIN_SYM_ERROR => SymbolMetadata {
            visible: true,
            named: true,
            supertype: false,
        },
        BUILTIN_SYM_ERROR_REPEAT => SymbolMetadata::default(),
        _ => language.symbol_metadata[usize::from(symbol)],
    }
}

/// [`VISIBLE`] and [`NAMED`] as the grammar sets them for a symbol.
#[inline]
pub(crate) fn symbol_flags(language: &LanguageTables, symbol: Symbol) -> u16 {
    let metadata = symbol_metadata(language, symbol);
    (u16::from(metadata.visible) * VISIBLE) | (u16::from(metadata.named) * NAMED)
}

/// The symbol that callers see. Several symbols can have the same name.
#[inline]
pub(crate) fn public_symbol(language: &LanguageTables, symbol: Symbol) -> Symbol {
    if symbol == BUILTIN_SYM_ERROR {
        symbol
    } else {
        language.public_symbol_map[usize::from(symbol)]
    }
}

/// The symbol with this name, or 0. C compares only the length of `name`, so every start of
/// `ERROR` finds the error symbol.
pub(crate) fn symbol_for_name(language: &LanguageTables, name: &[u8], named: bool) -> Symbol {
    if named && b"ERROR".starts_with(name) {
        return BUILTIN_SYM_ERROR;
    }
    let symbol = (0..symbol_count(language)).find(|&symbol| {
        let metadata = language.symbol_metadata[symbol];
        (metadata.visible || metadata.supertype)
            && metadata.named == named
            && language.symbol_names[symbol].as_bytes() == name
    });
    symbol.map_or(0, |symbol| language.public_symbol_map[symbol])
}

pub(crate) fn field_id_for_name(language: &LanguageTables, name: &[u8]) -> FieldId {
    let field = language
        .field_names
        .iter()
        .position(|field| field.is_some_and(|field| field.as_bytes() == name));
    field.unwrap_or(0) as FieldId
}

pub(crate) fn subtypes(language: &LanguageTables, supertype: Symbol) -> &[Symbol] {
    if language.abi_version < LANGUAGE_VERSION_WITH_RESERVED_WORDS
        || !symbol_metadata(language, supertype).supertype
    {
        return &[];
    }
    let slice = language.supertype_map_slices[usize::from(supertype)];
    &language.supertype_map_entries[usize::from(slice.index)..][..usize::from(slice.length)]
}

/// The names that a production gives to its children, by their index without extras. 0 keeps the
/// child's own name. The slice is empty if the production renames nothing.
#[inline]
pub(crate) fn alias_sequence(language: &LanguageTables, production: u16) -> &[Symbol] {
    if production == 0 {
        return &[];
    }
    let length = usize::from(language.max_alias_sequence_length);
    &language.alias_sequences[usize::from(production) * length..][..length]
}

/// The name that a production gives to a child. As in C, the index can be past the names of the
/// production, for an extra after the last child, and then the names of the next one follow.
pub(crate) fn alias_at(language: &LanguageTables, production: u16, index: u32) -> Symbol {
    if production == 0 {
        return 0;
    }
    let row = usize::from(production) * usize::from(language.max_alias_sequence_length);
    let alias = language.alias_sequences.get(row + index as usize);
    alias.copied().unwrap_or(0)
}

/// Which productions name or rename their children. Most do neither, and a node asks for each child.
pub(crate) struct Productions(Box<[u8]>);

impl Productions {
    const ALIASES: u8 = 1;
    const FIELDS: u8 = 2;

    pub(crate) fn new(language: &LanguageTables) -> Self {
        let productions = 0..language.production_id_count as u16;
        Self(
            productions
                .map(|production| {
                    let has_aliases = alias_sequence(language, production)
                        .iter()
                        .any(|&alias| alias != 0);
                    let has_fields = !field_map(language, production).is_empty();
                    (u8::from(has_aliases) * Self::ALIASES) | (u8::from(has_fields) * Self::FIELDS)
                })
                .collect(),
        )
    }

    /// Whether the children of a production are nodes with their own names and no fields.
    #[inline]
    pub(crate) fn is_plain(&self, production: u16) -> bool {
        self.0[usize::from(production)] == 0
    }

    #[inline]
    pub(crate) fn has_aliases(&self, production: u16) -> bool {
        self.0[usize::from(production)] & Self::ALIASES != 0
    }
}

/// The fields of a production, sorted by field.
#[inline]
pub(crate) fn field_map(language: &LanguageTables, production: u16) -> &[FieldMapEntry] {
    let Some(slice) = language.field_map_slices.get(usize::from(production)) else {
        return &[];
    };
    &language.field_map_entries[usize::from(slice.index)..][..usize::from(slice.length)]
}

/// All public names that `symbol` can have in a tree.
pub(crate) fn aliases_for_symbol(language: &LanguageTables, symbol: Symbol) -> &[Symbol] {
    let map = &language.alias_map;
    let mut index = 0;
    while map[index] != 0 && map[index] <= symbol {
        let count = usize::from(map[index + 1]);
        if map[index] == symbol {
            return &map[index + 2..index + 2 + count];
        }
        index += 2 + count;
    }
    &language.public_symbol_map[usize::from(symbol)..=usize::from(symbol)]
}

pub(crate) fn state_is_primary(language: &LanguageTables, state: StateId) -> bool {
    state == language.primary_state_ids.get(usize::from(state))
}
