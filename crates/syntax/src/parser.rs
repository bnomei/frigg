//! The parser (`parser.c`): a table-driven LR parser that follows several versions of the stack
//! where the grammar is ambiguous or the file has errors.

use std::cmp::Ordering;

use frigg_syntax_tables::{
    BUILTIN_SYM_END, BUILTIN_SYM_ERROR, ExternalScanner, LanguageTables, Lexer, ParseAction,
    SERIALIZATION_BUFFER_SIZE, StateId, Symbol, skip_byte_order_mark,
};

use crate::arena::{
    Arena, EXTERNAL, EXTRA, KEYWORD, MISSING, NAMED, NEW_STATE, NodeId, Parent, Totals, VISIBLE,
    extent_cost,
};
use crate::language::{
    BUILTIN_SYM_ERROR_REPEAT, ERROR_COST_PER_RECOVERY, ERROR_COST_PER_SKIPPED_CHAR,
    ERROR_COST_PER_SKIPPED_LINE, ERROR_COST_PER_SKIPPED_TREE, ERROR_STATE, Language, ParseTable,
    Productions, TableEntry, alias_sequence, is_reserved_word, lex_mode, lookup, state_after,
    symbol_flags, valid_tokens,
};
use crate::lines::Lines;
use crate::share::Share;
use crate::stack::{Slice, Stack};
use crate::tree::{Builder, Tree};

const START_STATE: StateId = 1;
const MAX_VERSION_COUNT: usize = 6;
const MAX_VERSION_COUNT_OVERFLOW: usize = 4;
const MAX_SUMMARY_DEPTH: u32 = 16;
const MAX_COST_DIFFERENCE: u32 = 18 * ERROR_COST_PER_SKIPPED_TREE;

/// The lex state of a parse state that must reduce without a lookahead, at the end of an extra that
/// is not a token.
const NO_LOOKAHEAD: u16 = u16::MAX;

/// A longer file has no tree. Offsets and node numbers have 32 bits, and a node needs up to eight
/// words.
const MAX_SOURCE_LENGTH: usize = 256 << 20;

/// The memory that the arena and the stack may take: so much, and more for each byte of the file.
/// Nodes that no version of the stack has any more do not count, see [`Parse::free_unused`]. Text
/// that nests deep where the grammar is ambiguous needs the most: 220 MB for 400 KB of `a<a<` in
/// Kotlin.
const FREE_BYTES: usize = 16 << 20;
const BYTES_PER_SOURCE_BYTE: usize = 1024;
/// What the bytes of a file behind the first [`DENSE_LENGTH`] add.
const BYTES_PER_LATER_BYTE: usize = 256;
const DENSE_LENGTH: usize = 256 << 10;
/// Keeps offsets into the arena below 32 bits.
const MAX_BYTES: usize = 3 << 30;

/// The parser looks for unused nodes when the arena and the stack take this much, and then each time
/// they take twice what was in use. Tests look earlier, because few files take 4 MiB.
const MIN_BYTES_TO_CHECK: usize = if cfg!(debug_assertions) {
    1 << 10
} else {
    4 << 20
};

/// The most bytes that a parse may read and free. It limits the time to about 10 seconds. After some
/// errors, each item of a list makes a new copy of the list before it, so that 12 KB need 600 MB. In
/// other files, the lexer reads to the end of the file for each `/*`, because nothing closes it.
///
/// Other work counts as the bytes that take about as long. A node of the stack that a walk visits
/// counts as one byte.
const MAX_WORK: usize = 3 << 29;
/// How many versions the parser compares in the time that one byte of [`MAX_WORK`] takes. After an
/// error it can have hundreds, and it compares each with all others.
const COMPARISONS_PER_BYTE: usize = 2;
/// What the comparison of two nodes counts as.
const BYTES_PER_COMPARED_PAIR: usize = 4;
/// What a token counts as that can follow in a state, when the parser tries them all.
const BYTES_PER_VALID_TOKEN: usize = 2;
/// What a state counts as that the parser could go back to after an error.
const BYTES_PER_SUMMARY_ENTRY: usize = 8;

/// How often all versions may go on without one that gets further in the file. For some texts of a
/// few bytes, C goes on without end. Others need many rounds: 800 classes after an open quote in Java
/// need 2,400, and then [`MAX_WORK`] ends the parse.
const MAX_ROUNDS_WITHOUT_PROGRESS: usize = 1 << 13;

/// Parses files of one grammar.
pub struct Parser {
    language: Language,
    productions: Productions,
    table: ParseTable,
    arena: Arena,
    stack: Stack,
    builder: Builder,
    scratch: Scratch,
    longest_source: usize,
}

struct Scratch {
    extras: Vec<NodeId>,
    other_extras: Vec<NodeId>,
    reductions: Vec<Reduction>,
    /// Tokens with their entries of the parse table.
    tokens: Vec<(Symbol, u16)>,
    /// The state that the external scanner writes after a token.
    serialized: [u8; SERIALIZATION_BUFFER_SIZE],
}

/// A reduce action without its place in the table.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Reduction {
    symbol: Symbol,
    count: u32,
    dynamic_precedence: i32,
    production: u16,
}

/// The token that the lexer returned last. Another version of the stack can use it too.
#[derive(Clone, Copy)]
struct CachedToken {
    token: NodeId,
    position: u32,
    /// The state of the external scanner before the token.
    scanner_state: u32,
    /// The parse state that the lexer read it for.
    parse_state: StateId,
}

#[derive(Clone, Copy)]
struct ErrorStatus {
    cost: u32,
    node_count: u32,
    dynamic_precedence: i32,
    is_in_error: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Comparison {
    TakeLeft,
    PreferLeft,
    None,
    PreferRight,
    TakeRight,
}

/// The parse of one file.
struct Parse<'a> {
    language: &'static LanguageTables,
    productions: &'a Productions,
    table: &'a mut ParseTable,
    source: &'a [u8],
    lines: Lines<'a>,
    /// For the external scanner. The grammar's own lexer needs no state.
    lexer: Lexer<'a>,
    scanner: Option<Box<dyn ExternalScanner>>,
    arena: &'a mut Arena,
    stack: &'a mut Stack,
    scratch: &'a mut Scratch,
    cached: CachedToken,
    /// The next token of the version that the parser works on. [`Parse::make_room`] keeps and
    /// renames it.
    lookahead: NodeId,
    finished: Option<NodeId>,
    accept_count: usize,
    /// The memory that the arena and the stack may take. 0 if the parser has to give up.
    max_bytes: usize,
    /// The arena and the stack take this much at the next [`Parse::free_unused`].
    next_check: usize,
    share: Share,
    /// How many bytes the parser has read and freed so far.
    work: usize,
}

fn max_bytes(source_length: usize) -> usize {
    let dense = source_length.min(DENSE_LENGTH);
    let later = source_length - dense;
    let bytes = FREE_BYTES + BYTES_PER_SOURCE_BYTE * dense + BYTES_PER_LATER_BYTE * later;
    bytes.min(MAX_BYTES)
}

impl Parser {
    #[must_use]
    pub fn new(language: Language) -> Self {
        Self {
            language,
            productions: Productions::new(language.tables),
            table: ParseTable::new(language.tables),
            arena: Arena::new(),
            stack: Stack::new(),
            builder: Builder::new(language.tables),
            scratch: Scratch {
                extras: Vec::new(),
                other_extras: Vec::new(),
                reductions: Vec::new(),
                tokens: Vec::new(),
                serialized: [0; SERIALIZATION_BUFFER_SIZE],
            },
            longest_source: MAX_SOURCE_LENGTH,
        }
    }

    /// Makes the parser give up on files of more than `bytes`.
    #[must_use]
    pub fn with_longest_source(mut self, bytes: usize) -> Self {
        self.longest_source = bytes;
        self
    }

    #[must_use]
    pub fn language(&self) -> Language {
        self.language
    }

    /// Parses a file. Text that the grammar does not allow becomes `ERROR` nodes. A file that takes
    /// too much memory or time is one `ERROR` node without children. Returns `None` for a file of
    /// more than 256 MiB.
    #[must_use]
    pub fn parse(&mut self, source: impl AsRef<[u8]>) -> Option<Tree> {
        self.parse_bytes(source.as_ref())
    }

    fn parse_bytes(&mut self, source: &[u8]) -> Option<Tree> {
        if source.len() > MAX_SOURCE_LENGTH {
            return None;
        }
        // After a panic, the nodes of another file are still here.
        self.clear();
        let tables = self.language.tables;
        let mut parse = Parse {
            language: tables,
            productions: &self.productions,
            table: &mut self.table,
            source,
            lines: Lines::new(source),
            lexer: Lexer::new(source),
            scanner: tables.external_scanner.as_ref().map(|s| (s.create)()),
            arena: &mut self.arena,
            stack: &mut self.stack,
            scratch: &mut self.scratch,
            cached: CachedToken {
                token: NodeId::NONE,
                position: 0,
                scanner_state: 0,
                parse_state: 0,
            },
            lookahead: NodeId::NONE,
            finished: None,
            accept_count: 0,
            max_bytes: max_bytes(source.len()),
            next_check: MIN_BYTES_TO_CHECK,
            share: Share::default(),
            work: 0,
        };
        let root = if source.len() <= self.longest_source {
            parse.run()
        } else {
            None
        };
        let gave_up = root.is_none();
        let root = root.unwrap_or_else(|| parse.push_error_for_file());
        let lines = parse.lines.finish();
        let share = parse.share;
        let mut tree =
            self.builder
                .build(self.language, &self.productions, &self.arena, root, lines);
        tree.parser_gave_up = gave_up;
        self.clear();
        drop(share);
        Some(tree)
    }

    fn clear(&mut self) {
        self.arena.clear();
        self.stack.clear();
        self.builder.clear();
    }
}

impl Parse<'_> {
    /// Returns the root, or `None` for a file that takes too much memory or time.
    fn run(&mut self) -> Option<NodeId> {
        let mut last_position = 0;
        let mut rounds = 0;
        while rounds < MAX_ROUNDS_WITHOUT_PROGRESS {
            rounds += 1;
            let mut version = 0;
            while version < self.stack.version_count() {
                while self.stack.is_active(version) {
                    if !self.make_room() {
                        return None;
                    }
                    self.advance(version);
                    let position = self.stack.position(version);
                    if position > last_position {
                        (last_position, rounds) = (position, 0);
                        break;
                    }
                    if version > 0 && position == last_position {
                        break;
                    }
                }
                version += 1;
            }
            let min_error_cost = self.condense_stack();
            if let Some(finished) = self.finished
                && self.arena.error_cost(finished) < min_error_cost
            {
                self.stack.remove_all_versions();
                return Some(finished);
            }
            if version == 0 {
                // Each version ended in a tree, or the parser gave up in the last one.
                return self.finished;
            }
        }
        None
    }

    /// The memory that the arena and the stack take.
    #[inline]
    fn bytes(&self) -> usize {
        self.arena.bytes() + self.stack.bytes()
    }

    /// Frees unused nodes if all nodes take much memory. Returns `false` if the parser gives the file
    /// up. [`Parse::lookahead`] has to hold the token of a version that is between two reductions.
    #[inline]
    fn make_room(&mut self) -> bool {
        if self.bytes() >= self.next_check && !self.free_unused() {
            self.give_up();
            return false;
        }
        true
    }

    /// Frees the nodes that only versions had that the parser gave up. Returns `false` if the file
    /// takes too much memory or time.
    #[cold]
    fn free_unused(&mut self) -> bool {
        let before = self.bytes();
        self.stack.free_unused();
        let held = [self.cached.token, self.lookahead];
        let trees = self.stack.trees().chain(held);
        let states = self.stack.scanner_states();
        let renames = self.arena.free_unused(
            trees.chain(self.finished),
            states.chain([self.cached.scanner_state]),
        );
        self.stack.rename(&renames);
        self.cached.token = renames.node(self.cached.token);
        self.lookahead = renames.node(self.lookahead);
        self.cached.scanner_state = renames.scanner_state(self.cached.scanner_state);
        self.finished = self.finished.map(|tree| renames.node(tree));
        let bytes = self.bytes();
        self.work += before - bytes;
        self.next_check = (2 * bytes).max(MIN_BYTES_TO_CHECK).min(self.max_bytes);
        // With less space left, the parser would have to look for unused nodes again and again.
        if bytes >= self.max_bytes / 8 * 7 || self.work >= MAX_WORK {
            return false;
        }
        self.share.grow(self.next_check);
        true
    }

    /// Adds the walks over the stack since the last call to the work.
    #[cold]
    fn count_steps(&mut self) {
        let steps = self.stack.take_steps();
        self.count_work(steps);
    }

    fn count_work(&mut self, count: usize) {
        self.work += count;
        if self.work >= MAX_WORK {
            self.give_up();
        }
    }

    /// Makes the next step the last one.
    #[cold]
    fn give_up(&mut self) {
        (self.max_bytes, self.next_check, self.finished) = (0, 0, None);
    }

    fn gave_up(&self) -> bool {
        self.max_bytes == 0
    }

    // ---- Versions

    fn version_status(&mut self, version: usize) -> ErrorStatus {
        let is_paused = self.stack.is_paused(version);
        let mut cost = self.stack.error_cost(version);
        if is_paused {
            cost += ERROR_COST_PER_SKIPPED_TREE;
        }
        ErrorStatus {
            cost,
            node_count: self.stack.node_count_since_error(version),
            dynamic_precedence: self.stack.dynamic_precedence(version),
            is_in_error: is_paused || self.stack.state(version) == ERROR_STATE,
        }
    }

    /// Whether another version makes it pointless to go on with one that has these costs.
    fn better_version_exists(&mut self, version: usize, is_in_error: bool, cost: u32) -> bool {
        if let Some(finished) = self.finished
            && self.arena.error_cost(finished) <= cost
        {
            return true;
        }
        let position = self.stack.position(version);
        let status = ErrorStatus {
            cost,
            is_in_error,
            dynamic_precedence: self.stack.dynamic_precedence(version),
            node_count: self.stack.node_count_since_error(version),
        };
        (0..self.stack.version_count()).any(|other| {
            if other == version
                || !self.stack.is_active(other)
                || self.stack.position(other) < position
            {
                return false;
            }
            match compare(status, self.version_status(other)) {
                Comparison::TakeRight => true,
                Comparison::PreferRight => self.stack.can_merge(self.arena, other, version),
                _ => false,
            }
        })
    }

    /// Sorts the versions, merges and removes some, and starts the recovery of a version that has no
    /// valid lookahead. Returns the lowest cost of a version that is not in an error.
    fn condense_stack(&mut self) -> u32 {
        if self.stack.version_count() == 1 && self.stack.is_active(0) && self.finished.is_none() {
            // Most of a file has one version. There is nothing to compare it with, and nobody asks
            // for the cost, but the stack notes the lowest node count.
            self.stack.node_count_since_error(0);
            return 0;
        }
        self.count_steps();
        let mut min_error_cost = u32::MAX;
        let mut i = 0;
        while i < self.stack.version_count() {
            if self.stack.is_halted(i) {
                self.stack.remove_version(i);
                continue;
            }
            let status = self.version_status(i);
            if !status.is_in_error && status.cost < min_error_cost {
                min_error_cost = status.cost;
            }
            // `i` can become smaller here, down to -1 in C.
            let mut j = 0;
            let mut end = i;
            while j < end {
                let other = self.version_status(j);
                match compare(other, status) {
                    Comparison::TakeLeft => {
                        self.stack.remove_version(end);
                        i -= 1;
                        break;
                    }
                    Comparison::PreferLeft | Comparison::None => {
                        if self.stack.merge(self.arena, j, end) {
                            i -= 1;
                            break;
                        }
                    }
                    Comparison::PreferRight => {
                        if self.stack.merge(self.arena, j, end) {
                            i -= 1;
                            break;
                        }
                        self.stack.swap_versions(end, j);
                    }
                    Comparison::TakeRight => {
                        self.stack.remove_version(j);
                        i -= 1;
                        end -= 1;
                        continue;
                    }
                }
                j += 1;
            }
            i += 1;
        }
        while self.stack.version_count() > MAX_VERSION_COUNT {
            self.stack.remove_version(MAX_VERSION_COUNT);
        }

        let mut has_unpaused_version = false;
        let mut count = self.stack.version_count();
        let mut i = 0;
        while i < count {
            if !self.stack.is_paused(i) {
                has_unpaused_version = true;
            } else if !has_unpaused_version && self.accept_count < MAX_VERSION_COUNT {
                min_error_cost = self.stack.error_cost(i);
                let lookahead = self.stack.resume(i);
                self.handle_error(i, lookahead);
                has_unpaused_version = true;
            } else {
                self.stack.remove_version(i);
                count -= 1;
                continue;
            }
            i += 1;
        }
        min_error_cost
    }

    // ---- Tokens

    /// The last token, if the lexer would return it here too.
    fn cached_token(&mut self, version: usize, state: StateId) -> Option<(NodeId, TableEntry)> {
        let CachedToken {
            token,
            position,
            scanner_state,
            parse_state,
        } = self.cached;
        if token.is_none()
            || position != self.stack.position(version)
            || !self
                .arena
                .scanner_states
                .equal(scanner_state, self.stack.scanner_state(version))
        {
            return None;
        }
        let symbol = self.arena.symbol(token);
        let entry = self.table.entry(state, symbol);
        let mode = lex_mode(self.language, state);
        if mode.lex_state == NO_LOOKAHEAD {
            return None;
        }
        // A state with the same lexer finds the same token. The word token is an exception, because
        // the valid keywords depend on the state.
        let is_same = !entry.actions.is_empty()
            && lex_mode(self.language, parse_state) == mode
            && (symbol != self.language.keyword_capture_token
                || (self.arena.flags(token) & KEYWORD == 0 && parse_state == state));
        let is_empty = self.arena.start(token) == self.arena.end(token);
        let is_reusable = (!is_empty || symbol == BUILTIN_SYM_END)
            && mode.external_lex_state == 0
            && entry.is_reusable;
        (is_same || is_reusable).then_some((token, entry))
    }

    /// Reads the token after `version`. Returns [`NodeId::NONE`] if the state allows no lookahead.
    fn lex(&mut self, version: usize, state: StateId) -> NodeId {
        let mode = lex_mode(self.language, state);
        if mode.lex_state == NO_LOOKAHEAD {
            return NodeId::NONE;
        }
        let position = self.stack.position(version);
        if mode.external_lex_state != 0
            && let Some(token) = self.scan(
                version,
                state,
                position,
                mode.external_lex_state,
                state == ERROR_STATE,
            )
        {
            return token;
        }
        let start = match position {
            0 => skip_byte_order_mark(self.source),
            position => position as usize,
        };
        let found = self.language.lexer.run(self.source, start, mode.lex_state);
        self.count_work(found.position - start);
        if found.is_token() {
            self.finish_token(found.symbol, state, (found.start, found.end))
        } else {
            self.lex_in_error_mode(version, state, position)
        }
    }

    /// Creates a token that the grammar's lexer found. A word can be a keyword.
    #[inline]
    fn finish_token(
        &mut self,
        mut symbol: Symbol,
        state: StateId,
        (start, end): (usize, usize),
    ) -> NodeId {
        // The lexer can skip blank space after an empty token, and look for a longer one there.
        let start = start.min(end);
        let mut flags = 0;
        if symbol == self.language.keyword_capture_token
            && symbol != 0
            && let Some(keywords) = &self.language.keyword_lexer
        {
            let keyword = keywords.run(self.source, start, 0);
            if keyword.is_token() {
                flags = KEYWORD;
                if keyword.end == end
                    && (self.table.has_actions(state, keyword.symbol)
                        || is_reserved_word(self.language, state, keyword.symbol))
                {
                    symbol = keyword.symbol;
                }
            }
        }
        flags |= token_flags(self.language, symbol);
        self.arena
            .push_token(symbol, flags, (start as u32, end as u32), 0)
    }

    /// Runs the external scanner at `position`.
    fn scan(
        &mut self,
        version: usize,
        state: StateId,
        position: u32,
        external_state: u16,
        is_error: bool,
    ) -> Option<NodeId> {
        let scanner = self.scanner.as_mut()?;
        let tables = self.language.external_scanner.as_ref()?;
        let count = self.language.external_token_count as usize;
        let valid = &tables.states[usize::from(external_state) * count..][..count];
        let before = self.stack.scanner_state(version);
        self.lexer.reset(position as usize);
        self.lexer.start();
        scanner.deserialize(self.arena.scanner_states.get(before));
        let length = scanner
            .scan(&mut self.lexer, valid)
            .then(|| scanner.serialize(&mut self.scratch.serialized));
        self.count_work(self.lexer.read_since(position as usize));
        let bytes = &self.scratch.serialized[..length?];
        let is_new_state = self.arena.scanner_states.get(before) != bytes;
        let (start, end) = self.lexer.finish();
        let symbol = tables.symbol_map[usize::from(self.lexer.result_symbol())];
        // An empty token that changes nothing can come again and again. So it does not count while
        // the parser recovers from an error, where it accepts all tokens, or if it is an extra.
        if end <= position as usize
            && !is_new_state
            && (is_error
                || !self.stack.has_advanced_since_error(self.arena, version)
                || self.table.next_state(state, symbol) == state)
        {
            return None;
        }
        let after = if is_new_state {
            self.arena.scanner_states.add(bytes)
        } else {
            before
        };
        let mut flags = token_flags(self.language, symbol) | EXTERNAL;
        if is_new_state {
            flags |= NEW_STATE;
        }
        let span = (start as u32, end as u32);
        Some(self.arena.push_token(symbol, flags, span, after))
    }

    /// Looks for any token of the grammar, and skips the characters that start none. The skipped
    /// characters become an error token.
    #[cold]
    fn lex_in_error_mode(&mut self, version: usize, state: StateId, start: u32) -> NodeId {
        let mode = lex_mode(self.language, ERROR_STATE);
        let mut skipped: Option<(u32, u32)> = None;
        let mut position = start;
        while self.max_bytes > 0 {
            if mode.external_lex_state != 0
                && let Some(token) =
                    self.scan(version, state, position, mode.external_lex_state, true)
            {
                return skipped.map_or(token, |span| self.push_error_token(span));
            }
            let from = match position {
                0 => skip_byte_order_mark(self.source),
                position => position as usize,
            };
            let found = self.language.lexer.run(self.source, from, mode.lex_state);
            self.count_work(found.position - from);
            if found.is_token() {
                return match skipped {
                    Some(span) => self.push_error_token(span),
                    None => self.finish_token(found.symbol, state, (found.start, found.end)),
                };
            }
            let (_, end) = skipped.get_or_insert((found.start as u32, found.start as u32));
            position = found.position as u32;
            if position == *end {
                if position as usize >= self.source.len() {
                    break;
                }
                self.lexer.reset(position as usize);
                self.lexer.advance(false);
                position = self.lexer.position() as u32;
            }
            *end = position;
        }
        self.push_error_token(skipped.unwrap_or((start, start)))
    }

    fn push_error_token(&mut self, span: (u32, u32)) -> NodeId {
        self.arena
            .push_token(BUILTIN_SYM_ERROR, VISIBLE | NAMED, span, 0)
    }
    // ---- Actions

    /// Processes one token in `version`: all reductions before it, and then the token.
    fn advance(&mut self, version: usize) {
        let mut state = self.stack.state(version);
        let (mut lookahead, mut entry) = match self.cached_token(version, state) {
            Some(cached) => cached,
            None => self.read_token(version, state),
        };
        loop {
            // An ambiguous state has several actions. Each reduction creates a version of the
            // stack, and a shift changes this version and ends the loop.
            let mut did_reduce = false;
            let mut last_reduction = None;
            for action in entry.actions.iter() {
                match action {
                    ParseAction::Shift {
                        repetition: true, ..
                    } => {}
                    ParseAction::Shift {
                        state: next, extra, ..
                    } => {
                        let next = if extra { state } else { next };
                        self.shift(version, lookahead, next, extra);
                        return;
                    }
                    ParseAction::Reduce {
                        symbol,
                        child_count,
                        dynamic_precedence,
                        production_id,
                    } => {
                        let reduction = Reduction {
                            symbol,
                            count: u32::from(child_count),
                            dynamic_precedence: i32::from(dynamic_precedence),
                            production: production_id,
                        };
                        let ends_extra = lookahead.is_none();
                        did_reduce = true;
                        if entry.actions.len() == 1
                            && self.reduce_only_version(reduction, ends_extra)
                        {
                            last_reduction = Some(version);
                        } else {
                            last_reduction = self
                                .reduce(version, reduction, ends_extra)
                                .or(last_reduction);
                        }
                    }
                    ParseAction::Accept => {
                        self.accept(version, lookahead);
                        return;
                    }
                    ParseAction::Recover => {
                        self.recover(version, lookahead);
                        return;
                    }
                }
            }
            if let Some(reduction) = last_reduction {
                if reduction != version {
                    self.stack.renumber_version(reduction, version);
                    self.stack.compact();
                    // The reduction pushed the extras at the end again, and a file can have thousands
                    // in a row.
                    if !self.scratch.extras.is_empty() {
                        self.count_steps();
                        self.lookahead = lookahead;
                        if !self.make_room() {
                            return;
                        }
                        lookahead = self.lookahead;
                    }
                }
                state = self.stack.state(version);
                if lookahead.is_none() {
                    // An extra ended here. The state below it can have a lookahead.
                    (lookahead, entry) = self.read_token(version, state);
                } else {
                    entry = self.table.entry(state, self.arena.symbol(lookahead));
                }
                continue;
            }
            if did_reduce {
                // The new version merged into another one.
                self.stack.halt(version);
                return;
            }
            // A keyword that is not valid here can be a plain word.
            let symbol = self.arena.symbol(lookahead);
            let word = self.language.keyword_capture_token;
            if self.arena.flags(lookahead) & KEYWORD != 0
                && symbol != word
                && !is_reserved_word(self.language, state, symbol)
            {
                entry = self.table.entry(state, word);
                if !entry.actions.is_empty() {
                    let kept = self.arena.flags(lookahead) & !(VISIBLE | NAMED);
                    let flags = kept | symbol_flags(self.language, word);
                    lookahead = self.arena.copy_token(lookahead, word, flags);
                    continue;
                }
            }
            if state == ERROR_STATE {
                self.recover(version, lookahead);
            } else {
                // Other versions may do better, so the recovery waits for them.
                self.stack.pause(version, lookahead);
            }
            return;
        }
    }

    /// Reads a token and finds its actions. Without a lookahead, the actions are those for the end
    /// of the file.
    #[inline]
    fn read_token(&mut self, version: usize, state: StateId) -> (NodeId, TableEntry) {
        let token = self.lex(version, state);
        let mut symbol = BUILTIN_SYM_END;
        if !token.is_none() {
            symbol = self.arena.symbol(token);
            self.cached = CachedToken {
                token,
                position: self.stack.position(version),
                scanner_state: self.stack.scanner_state(version),
                parse_state: state,
            };
        }
        (token, self.table.entry(state, symbol))
    }

    #[inline]
    fn shift(&mut self, version: usize, token: NodeId, state: StateId, is_extra: bool) {
        let mut token = token;
        let flags = self.arena.flags(token);
        if is_extra != (flags & EXTRA != 0) {
            token = self
                .arena
                .copy_token(token, self.arena.symbol(token), flags ^ EXTRA);
        }
        self.stack.push(self.arena, version, token, state);
        if flags & EXTERNAL != 0 {
            let after = self.arena.scanner_state(token);
            self.stack.set_scanner_state(version, after);
        }
    }

    /// Reduces the only version in place. Returns `false`, without a change, if there are several
    /// versions or if the version is not a simple list at its end.
    #[inline]
    fn reduce_only_version(&mut self, reduction: Reduction, ends_extra: bool) -> bool {
        let Some(run) = self.stack.run(reduction.count) else {
            return false;
        };
        let (base, last) = (*self.stack.node(run.base), *self.stack.node(run.last));
        let trees = self.stack.nodes(run.base + 1..=run.last);
        // Each stack node has the totals of all trees below it. An alias can make a hidden child
        // visible, which they do not count.
        let mut totals = last.totals.minus(base.totals);
        if self.productions.has_aliases(reduction.production) {
            let aliases = alias_sequence(self.language, reduction.production);
            let children = trees.iter().filter(|node| !node.is_extra).zip(aliases);
            totals.node_count += children
                .filter(|(node, alias)| **alias != 0 && self.arena.flags(node.tree) & VISIBLE == 0)
                .count() as u32;
        }
        totals.dynamic_precedence += reduction.dynamic_precedence;
        let state = self.table.next_state(base.state, reduction.symbol);
        let mut flags = symbol_flags(self.language, reduction.symbol);
        if ends_extra && state == base.state {
            flags |= EXTRA;
        }
        let start = match trees {
            [] => base.position,
            [first, ..] => self.arena.start(first.tree),
        };
        let parent = Parent {
            symbol: reduction.symbol,
            flags,
            production: reduction.production,
            start,
            end: last.position,
            totals,
        };
        let parent = self
            .arena
            .push_parent(parent, trees.iter().map(|node| node.tree));
        self.scratch.extras.clear();
        if run.last != run.top {
            let extras = self.stack.nodes(run.last + 1..=run.top);
            self.scratch
                .extras
                .extend(extras.iter().map(|node| node.tree));
            self.count_work(self.scratch.extras.len());
        }
        self.stack.truncate(run.base);
        self.stack.push(self.arena, 0, parent, state);
        for &extra in &self.scratch.extras {
            self.stack.push(self.arena, 0, extra, state);
        }
        true
    }

    /// Reduces `version` into new versions, one for each stack node below the reduced trees. Returns
    /// the first one, if none merged into an existing version.
    fn reduce(&mut self, version: usize, reduction: Reduction, ends_extra: bool) -> Option<usize> {
        let initial_count = self.stack.version_count();
        let mut popped = self.stack.pop_count(self.arena, version, reduction.count);
        let mut slices = popped.drain(..).peekable();
        let halted = self.stack.halted_version_count();
        let mut removed = 0;
        while let Some(slice) = slices.next() {
            let new_version = slice.version - removed;
            if new_version > MAX_VERSION_COUNT + MAX_VERSION_COUNT_OVERFLOW + halted {
                self.stack.remove_version(new_version);
                removed += 1;
                while slices
                    .next_if(|next| next.version == slice.version)
                    .is_some()
                {}
                continue;
            }
            let mut children = slice.trees;
            self.take_trailing_extras(&mut children, false);
            let mut totals = self.summarize(reduction.symbol, reduction.production, &children);
            // Several paths can lead to the same node. The best one makes the parent.
            while let Some(next) = slices.next_if(|next| next.version == slice.version) {
                let mut others = next.trees;
                self.take_trailing_extras(&mut others, true);
                let other_totals = self.summarize(reduction.symbol, 0, &others);
                if self.select_right((totals, &children), (other_totals, &others)) {
                    std::mem::swap(&mut children, &mut others);
                    std::mem::swap(&mut self.scratch.extras, &mut self.scratch.other_extras);
                    totals = self.summarize(reduction.symbol, reduction.production, &children);
                }
                self.stack.recycle(others);
            }
            totals.dynamic_precedence += reduction.dynamic_precedence;
            let below = self.stack.state(new_version);
            let state = self.table.next_state(below, reduction.symbol);
            let mut flags = symbol_flags(self.language, reduction.symbol);
            if ends_extra && state == below {
                flags |= EXTRA;
            }
            let position = self.stack.position(new_version);
            let parent = self.push_node(
                (reduction.symbol, flags, reduction.production),
                totals,
                &children,
                position,
            );
            self.stack.recycle(children);
            self.stack.push(self.arena, new_version, parent, state);
            for &extra in &self.scratch.extras {
                self.stack.push(self.arena, new_version, extra, state);
            }
            self.count_work(new_version / COMPARISONS_PER_BYTE);
            for other in 0..new_version {
                if other != version && self.stack.merge(self.arena, other, new_version) {
                    removed += 1;
                    break;
                }
            }
        }
        drop(slices);
        self.stack.recycle_slices(popped);
        (self.stack.version_count() > initial_count).then_some(initial_count)
    }

    /// Whether the right ones of two arrays of trees for the same text are the better ones.
    fn select_right(
        &mut self,
        (left, left_trees): (Totals, &[NodeId]),
        (right, right_trees): (Totals, &[NodeId]),
    ) -> bool {
        let order = left
            .error_cost
            .cmp(&right.error_cost)
            .then(right.dynamic_precedence.cmp(&left.dynamic_precedence));
        if order.is_ne() {
            return order.is_gt();
        }
        if left.error_cost > 0 {
            return true;
        }
        let (order, pairs) = self.arena.compare(left_trees, right_trees);
        self.count_work(pairs * BYTES_PER_COMPARED_PAIR);
        order.is_gt()
    }

    /// Moves the extras at the end of `trees` to the scratch arrays.
    fn take_trailing_extras(&mut self, trees: &mut Vec<NodeId>, into_other: bool) {
        let extras = if into_other {
            &mut self.scratch.other_extras
        } else {
            &mut self.scratch.extras
        };
        let is_extra = |tree: &&NodeId| self.arena.is_extra(**tree);
        let count = trees.iter().rev().take_while(is_extra).count();
        extras.clear();
        extras.extend(trees.drain(trees.len() - count..));
    }

    fn summarize(&mut self, symbol: Symbol, production: u16, children: &[NodeId]) -> Totals {
        self.arena
            .summarize(self.language, &mut self.lines, symbol, production, children)
    }

    /// What `children` add to the totals of an error.
    fn sum_in_error(&mut self, children: &[NodeId]) -> Totals {
        self.arena
            .sum(self.language, &mut self.lines, true, 0, children)
    }

    fn push_node(
        &mut self,
        (symbol, flags, production): (Symbol, u16, u16),
        totals: Totals,
        children: &[NodeId],
        position: u32,
    ) -> NodeId {
        let (start, end) = self.arena.span(children, position);
        let parent = Parent {
            symbol,
            flags,
            production,
            start,
            end,
            totals,
        };
        self.arena.push_parent(parent, children.iter().copied())
    }

    /// Finishes a tree with all that is on the stack of `version`.
    fn accept(&mut self, version: usize, lookahead: NodeId) {
        self.stack.push(self.arena, version, lookahead, START_STATE);
        let max_trees = self.max_bytes / size_of::<NodeId>();
        let Some(paths) = self.stack.whole_paths(version, max_trees) else {
            self.give_up();
            return;
        };
        // Each path can make a root of a million children, so only the best one stays, in the place of
        // the first one that was better than what the parser had.
        let mut place_of_best = None;
        // Most paths of a file with an error differ only near its end. So the sum over the children
        // of the error goes on from the path before.
        let (mut last_trees, mut sum) = (Vec::new(), Totals::default());
        for path in paths {
            let mut trees = self.stack.trees_on(version, &path);
            // The extras before and after the start symbol become its children.
            let place = trees
                .iter()
                .rposition(|&tree| !self.arena.is_extra(tree))
                .expect("the stack holds a tree");
            let start = trees[place];
            let (symbol, production) = (self.arena.symbol(start), self.arena.production(start));
            trees.splice(place..=place, self.arena.children(start).iter().copied());
            let totals = if symbol == BUILTIN_SYM_ERROR {
                let pairs = trees.iter().zip(&last_trees);
                let shared = pairs.take_while(|(tree, last)| tree == last).count();
                sum = sum.minus(self.sum_in_error(&last_trees[shared..]));
                sum = sum.plus(self.sum_in_error(&trees[shared..]));
                let mut totals = sum;
                totals.error_cost += extent_cost(&mut self.lines, self.arena.span(&trees, 0));
                totals
            } else {
                self.summarize(symbol, production, &trees)
            };
            let flags = symbol_flags(self.language, symbol);
            let root = self.push_node((symbol, flags, production), totals, &trees, 0);
            if symbol == BUILTIN_SYM_ERROR {
                std::mem::swap(&mut trees, &mut last_trees);
            }
            self.stack.recycle(trees);
            self.accept_count += 1;
            let is_better = self.finished.is_none_or(|finished| {
                let (left, right) = (self.arena.totals(finished), self.arena.totals(root));
                self.select_right((left, &[finished]), (right, &[root]))
            });
            // The comparison can be the work that was too much.
            if self.gave_up() {
                break;
            }
            if is_better {
                let place = *place_of_best.get_or_insert(root);
                if place != root {
                    self.arena.remove_root(place);
                }
                self.finished = Some(place);
            } else {
                self.arena.remove_root(root);
            }
        }
        self.stack.halt(version);
    }

    // ---- Errors

    /// Makes all reductions that `lookahead` allows, or any token if `lookahead` is 0. That is also
    /// the end of the file, and C does not tell the two apart. Returns whether a version can shift
    /// the token then.
    fn do_all_potential_reductions(&mut self, starting_version: usize, lookahead: Symbol) -> bool {
        let initial_count = self.stack.version_count();
        let mut can_shift = false;
        let mut version = starting_version;
        let mut iteration = 0;
        while version < self.stack.version_count() {
            if !self.make_room() {
                return false;
            }
            let count = self.stack.version_count();
            iteration += 1;
            self.count_work(version.saturating_sub(initial_count) / COMPARISONS_PER_BYTE);
            if (initial_count..version).any(|other| self.stack.merge(self.arena, other, version)) {
                continue;
            }
            let state = self.stack.state(version);
            let mut tokens = std::mem::take(&mut self.scratch.tokens);
            if lookahead == 0 {
                valid_tokens(self.language, state, &mut tokens);
            } else {
                tokens.clear();
                tokens.push((lookahead, lookup(self.language, state, lookahead)));
            }
            self.count_work(tokens.len() * BYTES_PER_VALID_TOKEN);
            // Most tokens have the same actions as others.
            tokens.dedup_by_key(|&mut (_, entry)| entry);
            let mut reductions = std::mem::take(&mut self.scratch.reductions);
            reductions.clear();
            let mut has_shift = false;
            for &(_, entry) in &tokens {
                for action in self.language.action_list(usize::from(entry)).1.iter() {
                    match action {
                        ParseAction::Shift {
                            extra, repetition, ..
                        } => has_shift |= !extra && !repetition,
                        ParseAction::Recover => has_shift = true,
                        ParseAction::Reduce {
                            symbol,
                            child_count: count @ 1..,
                            dynamic_precedence,
                            production_id,
                        } => {
                            let reduction = Reduction {
                                symbol,
                                count: u32::from(count),
                                dynamic_precedence: i32::from(dynamic_precedence),
                                production: production_id,
                            };
                            // C compares only the symbol and the count.
                            let is_new = !reductions.iter().any(|other: &Reduction| {
                                (other.symbol, other.count) == (reduction.symbol, reduction.count)
                            });
                            if is_new {
                                reductions.push(reduction);
                            }
                        }
                        ParseAction::Reduce { .. } | ParseAction::Accept => {}
                    }
                }
            }
            self.scratch.tokens = tokens;
            let mut reduced = None;
            for &reduction in &reductions {
                reduced = self.reduce(version, reduction, false);
            }
            self.scratch.reductions = reductions;
            if has_shift {
                can_shift = true;
            } else if let Some(reduced) = reduced
                && iteration <= MAX_VERSION_COUNT
            {
                self.stack.renumber_version(reduced, version);
                continue;
            } else if lookahead != 0 {
                self.stack.remove_version(version);
            }
            version = if version == starting_version {
                count
            } else {
                version + 1
            };
        }
        can_shift
    }

    /// Starts the recovery of a version that has no valid lookahead.
    #[cold]
    fn handle_error(&mut self, version: usize, lookahead: NodeId) {
        let previous_count = self.stack.version_count();
        // After skipped tokens, a token may come that a reduction makes valid.
        self.lookahead = lookahead;
        self.do_all_potential_reductions(version, 0);
        if self.gave_up() {
            return;
        }
        let count = self.stack.version_count();
        let position = self.stack.position(version);
        let symbol = self.arena.symbol(self.lookahead);
        let mut did_insert = false;
        let mut current = version;
        while current < count {
            if !did_insert {
                did_insert = self.insert_missing_token(current, symbol, position);
            }
            self.stack
                .push(self.arena, current, NodeId::NONE, ERROR_STATE);
            current = if current == version {
                previous_count
            } else {
                current + 1
            };
        }
        for _ in previous_count..count {
            let did_merge = self.stack.merge(self.arena, version, previous_count);
            assert!(did_merge, "versions in the error state merge");
        }
        self.stack
            .record_summary(self.arena, version, MAX_SUMMARY_DEPTH);
        self.recover(version, self.lookahead);
    }

    /// Tries to go on with one more token before the lookahead, in a new version.
    fn insert_missing_token(&mut self, version: usize, lookahead: Symbol, position: u32) -> bool {
        let state = self.stack.state(version);
        let mut tokens = std::mem::take(&mut self.scratch.tokens);
        valid_tokens(self.language, state, &mut tokens);
        self.count_work(tokens.len() * BYTES_PER_VALID_TOKEN);
        let did_insert = tokens.iter().any(|&(missing, entry)| {
            let actions = self.language.action_list(usize::from(entry)).1;
            let after = state_after(state, actions);
            if after == 0 || after == state || !self.table.has_reduce_action(after, lookahead) {
                return false;
            }
            let with_missing = self.stack.copy_version(version);
            let flags = symbol_flags(self.language, missing) | MISSING;
            let token = self
                .arena
                .push_token(missing, flags, (position, position), 0);
            self.stack.push(self.arena, with_missing, token, after);
            self.do_all_potential_reductions(with_missing, lookahead)
        });
        self.scratch.tokens = tokens;
        did_insert
    }

    /// Goes back to a state in which `lookahead` is valid, in a new version, and also skips the
    /// token in this version.
    #[cold]
    fn recover(&mut self, version: usize, lookahead: NodeId) {
        let mut did_recover = false;
        let previous_count = self.stack.version_count();
        let position = self.stack.position(version);
        let node_count = self.stack.node_count_since_error(version);
        let current_cost = self.stack.error_cost(version);
        let symbol = self.arena.symbol(lookahead);
        if symbol != BUILTIN_SYM_ERROR {
            let summary = self.stack.take_summary(version);
            self.count_work(summary.len() * BYTES_PER_SUMMARY_ENTRY);
            for entry in &summary {
                if entry.state == ERROR_STATE || entry.position == position {
                    continue;
                }
                let depth = entry.depth + u32::from(node_count > 0);
                let would_merge = (0..previous_count).any(|other| {
                    self.stack.state(other) == entry.state && self.stack.position(other) == position
                });
                if would_merge {
                    continue;
                }
                let cost = current_cost
                    + entry.depth * ERROR_COST_PER_SKIPPED_TREE
                    + (position - entry.position) * ERROR_COST_PER_SKIPPED_CHAR
                    + self.lines.between(entry.position, position) * ERROR_COST_PER_SKIPPED_LINE;
                if self.better_version_exists(version, false, cost) {
                    break;
                }
                if self.table.has_actions(entry.state, symbol)
                    && self.recover_to_state(version, depth, entry.state)
                {
                    did_recover = true;
                    break;
                }
            }
            self.stack.set_summary(version, summary);
        }
        self.count_steps();
        let mut other = previous_count;
        while other < self.stack.version_count() {
            if self.stack.is_active(other) {
                other += 1;
            } else {
                self.stack.remove_version(other);
            }
        }

        if symbol == BUILTIN_SYM_END {
            // The error goes on to the end of the file.
            let error = self.push_error(&[], false, position);
            self.stack.push(self.arena, version, error, START_STATE);
            self.accept(version, lookahead);
            return;
        }
        let end = self.arena.end(lookahead);
        let cost = current_cost
            + ERROR_COST_PER_SKIPPED_TREE
            + (end - position) * ERROR_COST_PER_SKIPPED_CHAR
            + self.lines.between(position, end) * ERROR_COST_PER_SKIPPED_LINE;
        let flags = self.arena.flags(lookahead);
        if (did_recover
            && (self.stack.version_count() > MAX_VERSION_COUNT || flags & NEW_STATE != 0))
            || self.better_version_exists(version, false, cost)
        {
            self.stack.halt(version);
            return;
        }

        // An extra costs nothing.
        let mut skipped = lookahead;
        let actions = self.table.entry(START_STATE, symbol).actions;
        if let Some(ParseAction::Shift { extra: true, .. }) = actions.last() {
            skipped = self.arena.copy_token(lookahead, symbol, flags | EXTRA);
        }
        let mut error = self.push_error_repeat(&[skipped], position);
        if node_count > 0 {
            // The tokens skipped before are at the top of the stack.
            let mut slices = self.stack.pop_count(self.arena, version, 1);
            let first = slices.remove(0);
            self.stack.recycle_slices(slices);
            while self.stack.version_count() > first.version + 1 {
                self.stack.remove_version(first.version + 1);
            }
            self.stack.renumber_version(first.version, version);
            let mut trees = first.trees;
            trees.push(error);
            error = self.push_error_repeat(&trees, position);
            self.stack.recycle(trees);
        }
        self.stack.push(self.arena, version, error, ERROR_STATE);
        if flags & EXTERNAL != 0 {
            let after = self.arena.scanner_state(lookahead);
            self.stack.set_scanner_state(version, after);
        }
    }

    /// Creates versions that go on in `goal`, `depth` trees below the top. An error node holds these
    /// trees.
    fn recover_to_state(&mut self, version: usize, depth: u32, goal: StateId) -> bool {
        let mut slices = self.stack.pop_count(self.arena, version, depth);
        let mut previous = None;
        for slice in slices.drain(..) {
            let Slice { version, mut trees } = slice;
            if previous == Some(version) {
                self.stack.recycle(trees);
                continue;
            }
            if self.stack.state(version) != goal {
                self.stack.halt(version);
                self.stack.recycle(trees);
                continue;
            }
            // An error before this one becomes a part of it.
            if let Some(errors) = self.stack.pop_error(self.arena, version) {
                let mut children = self.stack.spare_trees();
                children.extend_from_slice(self.arena.children(errors[0]));
                if !children.is_empty() {
                    let nested = self.push_error_repeat(&children, 0);
                    trees.insert(0, nested);
                }
                self.stack.recycle(children);
                self.stack.recycle(errors);
            }
            self.take_trailing_extras(&mut trees, false);
            if !trees.is_empty() {
                let position = self.stack.position(version);
                let error = self.push_error(&trees, true, position);
                self.stack.push(self.arena, version, error, goal);
            }
            self.stack.recycle(trees);
            for &extra in &self.scratch.extras {
                self.stack.push(self.arena, version, extra, goal);
            }
            previous = Some(version);
        }
        self.stack.recycle_slices(slices);
        previous.is_some()
    }

    fn push_error(&mut self, children: &[NodeId], is_extra: bool, position: u32) -> NodeId {
        let totals = self.summarize(BUILTIN_SYM_ERROR, 0, children);
        let flags = VISIBLE | NAMED | if is_extra { EXTRA } else { 0 };
        self.push_node((BUILTIN_SYM_ERROR, flags, 0), totals, children, position)
    }

    /// The tree of a file that the parser gives up.
    #[cold]
    fn push_error_for_file(&mut self) -> NodeId {
        let error = Parent {
            symbol: BUILTIN_SYM_ERROR,
            flags: VISIBLE | NAMED,
            production: 0,
            start: 0,
            end: self.source.len() as u32,
            totals: Totals {
                error_cost: ERROR_COST_PER_RECOVERY,
                ..Totals::default()
            },
        };
        self.arena.push_parent(error, std::iter::empty())
    }

    fn push_error_repeat(&mut self, children: &[NodeId], position: u32) -> NodeId {
        let totals = self.summarize(BUILTIN_SYM_ERROR_REPEAT, 0, children);
        self.push_node((BUILTIN_SYM_ERROR_REPEAT, 0, 0), totals, children, position)
    }
}

/// The flags of a token from its symbol. The end of the file is an extra.
#[inline]
fn token_flags(language: &LanguageTables, symbol: Symbol) -> u16 {
    let flags = symbol_flags(language, symbol);
    if symbol == BUILTIN_SYM_END {
        flags | EXTRA
    } else {
        flags
    }
}

fn compare(left: ErrorStatus, right: ErrorStatus) -> Comparison {
    if left.is_in_error != right.is_in_error {
        // A version outside of an error wins if it costs less.
        return match (left.is_in_error, left.cost.cmp(&right.cost)) {
            (false, Ordering::Less) => Comparison::TakeLeft,
            (false, _) => Comparison::PreferLeft,
            (true, Ordering::Greater) => Comparison::TakeRight,
            (true, _) => Comparison::PreferRight,
        };
    }
    // The cost difference counts more, the further the cheaper version has come.
    let is_clear = |cheap: ErrorStatus, other: ErrorStatus| {
        (other.cost - cheap.cost).wrapping_mul(1 + cheap.node_count) > MAX_COST_DIFFERENCE
    };
    match left.cost.cmp(&right.cost) {
        Ordering::Less if is_clear(left, right) => Comparison::TakeLeft,
        Ordering::Less => Comparison::PreferLeft,
        Ordering::Greater if is_clear(right, left) => Comparison::TakeRight,
        Ordering::Greater => Comparison::PreferRight,
        Ordering::Equal => match left.dynamic_precedence.cmp(&right.dynamic_precedence) {
            Ordering::Greater => Comparison::PreferLeft,
            Ordering::Less => Comparison::PreferRight,
            Ordering::Equal => Comparison::None,
        },
    }
}
