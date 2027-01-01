#![allow(unsafe_code)]
//! Table-driven lexer for Tree-sitter grammars. States select rows; ASCII characters
//! with identical transitions share a column. Non-ASCII input uses range tables.
//! [`LexTable::new`] validates the indices used by unchecked reads.

use crate::lexer::{DECODE_ERROR, blank_length, decode};
use crate::{DecodeError, StateId, Symbol, Table, fail};

/// The transition that ends a token.
pub const STOP: u16 = u16::MAX;
/// A transition's bit for a character that is blank space before the token.
pub const SKIP: u16 = 1;
/// A transition's bit for a state that accepts a token.
pub const ACCEPT: u16 = 2;
/// The place of the state in a transition.
pub const STATE_SHIFT: u32 = 2;
/// The entry of `accept` for a state that accepts no token.
pub const NO_TOKEN: Symbol = Symbol::MAX;
/// Stands for [`DECODE_ERROR`] in [`WideRange`]s.
pub const INVALID: u32 = 0x11_0000;

/// The transition for the characters `start..=end`, which are not ASCII.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WideRange {
    pub start: u32,
    pub end: u32,
    pub transition: u16,
}

/// The parts of a [`LexTable`], as the converter writes them.
#[derive(Clone, Copy)]
pub struct LexTableParts {
    /// The class of each ASCII character.
    pub classes: &'static [u8; 128],
    /// The class of the end of the file.
    pub end_class: u8,
    /// Each state has `1 << row_shift` transitions.
    pub row_shift: u8,
    /// Each entry is `STOP` or a state number packed with the `SKIP` and `ACCEPT` flags.
    pub transitions: Table<u16>,
    /// The token that each state accepts, or [`NO_TOKEN`].
    pub accept: Table<Symbol>,
    /// The set of [`WideRange`]s that each state uses.
    pub wide_sets: Table<u16>,
    /// Start index of each range set, followed by the total range count.
    pub wide_offsets: Table<u32>,
    /// Each set must be sorted and disjoint for binary search. Gaps stop the lexer.
    pub wide_ranges: Table<WideRange>,
}

/// The lexer of a grammar, or the lexer that recognizes its keywords.
#[derive(Clone, Copy)]
pub struct LexTable(LexTableParts);

/// Longest accepted token and the position reached during lookahead.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LexMatch {
    /// The token, or [`NO_TOKEN`].
    pub symbol: Symbol,
    /// Can be after `end`, if the lexer skipped blank space after an empty token.
    pub start: usize,
    pub end: usize,
    /// Where the lexer stopped, at or after `end`.
    pub position: usize,
}

impl LexTable {
    /// Validates the bounds needed for unchecked reads in [`LexTable::run`]:
    ///
    /// - every class is a column of a row, and every state has a whole row;
    /// - every transition is `STOP` or names a state, with `ACCEPT` only if that accepts a token;
    /// - every state has a set of ranges, and every set is a part of `wide_ranges`.
    pub fn new(parts: LexTableParts) -> Result<Self, DecodeError> {
        let states = parts.accept.len();
        let classes = parts.classes.iter().chain([&parts.end_class]);
        if parts.row_shift > 7
            || classes
                .into_iter()
                .any(|class| class >> parts.row_shift != 0)
        {
            return fail("a character class of a lex table is past the end of a row");
        }
        if parts.transitions.len() != states << parts.row_shift || parts.wide_sets.len() != states {
            return fail("a lex table has a state without its row");
        }
        let valid = |transition: u16| {
            let state = usize::from(transition >> STATE_SHIFT);
            transition == STOP
                || (state < states
                    && (transition & ACCEPT != 0) == (parts.accept.get(state) != NO_TOKEN))
        };
        if !parts.transitions.iter().all(valid)
            || !parts
                .wide_ranges
                .iter()
                .all(|range| valid(range.transition))
        {
            return fail("a transition of a lex table names an unknown state");
        }
        let offsets = parts.wide_offsets;
        if !parts
            .wide_sets
            .iter()
            .all(|set| usize::from(set) + 1 < offsets.len())
            || !offsets
                .iter()
                .zip(offsets.iter().skip(1))
                .all(|(a, b)| a <= b)
            || offsets
                .last()
                .is_some_and(|end| end as usize != parts.wide_ranges.len())
        {
            return fail("a lex table has a wrong set of character ranges");
        }
        Ok(Self(parts))
    }

    #[must_use]
    pub fn state_count(&self) -> usize {
        self.0.accept.len()
    }

    /// Accepted symbols in state order. Multiple states can accept the same symbol.
    pub fn tokens(&self) -> impl Iterator<Item = Symbol> {
        self.0.accept.iter().filter(|&symbol| symbol != NO_TOKEN)
    }

    /// Finds the longest accepted token from a byte offset and lex state.
    /// Unknown states return [`NO_TOKEN`] without advancing. For a match, resume
    /// at [`LexMatch::end`], not the furthest lookahead position.
    #[inline]
    #[must_use]
    pub fn run(&self, source: &[u8], position: usize, state: StateId) -> LexMatch {
        let table = &self.0;
        let mut found = LexMatch {
            symbol: NO_TOKEN,
            start: position,
            end: position,
            position,
        };
        let mut state = usize::from(state);
        if state >= table.accept.len() {
            return found;
        }
        found.symbol = table.accept.get(state);
        let is_blank = |at| matches!(source.get(at), Some(b' ' | b'\n'));
        if is_blank(position)
            && is_blank(position + 1)
            && let Some(next) = self.after_blanks(state)
        {
            state = next;
            found.position += blank_length(source, position);
            found.start = found.position;
        }
        loop {
            let mut size = 1;
            let column = match source.get(found.position) {
                // SAFETY: an ASCII character is less than 128.
                Some(&byte) if byte < 0x80 => unsafe {
                    *table.classes.get_unchecked(usize::from(byte))
                },
                Some(_) => {
                    let character;
                    (character, size) = decode(source, found.position);
                    let transition = self.wide_transition(state, character);
                    if transition == STOP {
                        return found;
                    }
                    state = found.follow(table, transition, size);
                    continue;
                }
                None => {
                    size = 0;
                    table.end_class
                }
            };
            // SAFETY: `state` is a state and `column` a column, so `new` checked that the
            // transition exists.
            let transition = unsafe {
                table
                    .transitions
                    .get_unchecked(state << table.row_shift | usize::from(column))
            };
            if transition == STOP {
                return found;
            }
            state = found.follow(table, transition, size);
        }
    }

    /// Skip a run of spaces and line feeds in bulk only if every nonempty run reaches
    /// the same non-accepting state.
    #[inline]
    fn after_blanks(&self, state: usize) -> Option<usize> {
        let transition = |state: usize, byte: u8| {
            let column = usize::from(self.0.classes[usize::from(byte)]);
            self.0.transitions.get(state << self.0.row_shift | column)
        };
        let first = transition(state, b' ');
        if first & (SKIP | ACCEPT) != SKIP {
            return None;
        }
        let next = usize::from(first >> STATE_SHIFT);
        let others = [
            transition(state, b'\n'),
            transition(next, b' '),
            transition(next, b'\n'),
        ];
        (others == [first; 3]).then_some(next)
    }

    #[inline(never)]
    fn wide_transition(&self, state: usize, character: i32) -> u16 {
        let character = match character {
            DECODE_ERROR => INVALID,
            character => character.cast_unsigned(),
        };
        let set = usize::from(self.0.wide_sets.get(state));
        let first = self.0.wide_offsets.get(set) as usize;
        let end = self.0.wide_offsets.get(set + 1) as usize;
        let (mut low, mut high) = (first, end);
        while low < high {
            let middle = low.midpoint(high);
            let range = self.0.wide_ranges.get(middle);
            if character < range.start {
                high = middle;
            } else if character > range.end {
                low = middle + 1;
            } else {
                return range.transition;
            }
        }
        STOP
    }
}

impl LexMatch {
    /// Whether the lexer accepted a token.
    #[inline]
    #[must_use]
    pub fn is_token(&self) -> bool {
        self.symbol != NO_TOKEN
    }

    /// Moves over a character and returns the next state. `transition` is one that `new` checked.
    #[inline(always)]
    fn follow(&mut self, table: &LexTableParts, transition: u16, size: usize) -> usize {
        self.position += size;
        if transition & SKIP != 0 && size != 0 {
            self.start = self.position;
        }
        let state = usize::from(transition >> STATE_SHIFT);
        if transition & ACCEPT != 0 {
            // SAFETY: `new` checked that the state of every transition exists.
            self.symbol = unsafe { table.accept.get_unchecked(state) };
            self.end = self.position;
        }
        state
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// Accepts `a`+ as token 1 and `a`+`é` as token 2, after blank space. State 3 waits for the end
    /// of the file after `b`, and accepts token 3 there.
    fn parts() -> LexTableParts {
        let mut classes = [0u8; 128];
        classes[usize::from(b' ')] = 1;
        classes[usize::from(b'a')] = 2;
        classes[usize::from(b'b')] = 3;
        let to = |state: u16, flags: u16| state << STATE_SHIFT | flags;
        let row = |space, a, b, end| [STOP, space, a, b, end, STOP, STOP, STOP];
        let rows = [
            row(to(0, SKIP), to(1, ACCEPT), to(3, 0), STOP),
            row(STOP, to(1, ACCEPT), STOP, STOP),
            row(STOP, STOP, STOP, STOP),
            row(STOP, STOP, STOP, to(4, ACCEPT)),
            row(STOP, STOP, STOP, STOP),
        ];
        LexTableParts {
            classes: Box::leak(Box::new(classes)),
            end_class: 4,
            row_shift: 3,
            transitions: Table::leak(rows.concat()),
            accept: Table::leak(vec![NO_TOKEN, 1, 2, NO_TOKEN, 3]),
            wide_sets: Table::leak(vec![0, 1, 0, 2, 0]),
            wide_offsets: Table::leak(vec![0, 0, 2, 3]),
            wide_ranges: Table::leak(vec![
                WideRange {
                    start: 0x80,
                    end: 0xa0,
                    transition: to(1, ACCEPT),
                },
                WideRange {
                    start: 0xe9,
                    end: 0xe9,
                    transition: to(2, ACCEPT),
                },
                WideRange {
                    start: INVALID,
                    end: INVALID,
                    transition: to(4, ACCEPT),
                },
            ]),
        }
    }

    #[test]
    fn run_finds_the_longest_token() {
        let table = LexTable::new(parts()).unwrap();
        let run = |source: &[u8], position| {
            let found = table.run(source, position, 0);
            (found.symbol, found.start, found.end, found.position)
        };
        assert_eq!(run(b"  aab", 0), (1, 2, 4, 4));
        assert_eq!(run("aéa".as_bytes(), 0), (2, 0, 3, 3));
        assert_eq!(run("a\u{90}\u{a1}".as_bytes(), 0), (1, 0, 3, 3));
        // `b` is a token only at the end of the file or before a byte that is not UTF-8.
        assert_eq!(run(b"b", 0), (3, 0, 1, 1));
        assert_eq!(run(b"b\xffa", 0), (3, 0, 2, 2));
        assert_eq!(run(b" ba", 0), (NO_TOKEN, 1, 0, 2));
        assert_eq!(run(b"a\0", 0), (1, 0, 1, 1));
        assert_eq!(run(b"", 0), (NO_TOKEN, 0, 0, 0));
        assert_eq!(table.run(b"a", 0, 9).symbol, NO_TOKEN);
    }

    #[test]
    fn run_skips_only_the_blanks_that_the_table_skips() {
        let to_3 = 3 << STATE_SHIFT | SKIP;
        // States 0 and 3 skip spaces and line feeds, except for one of these cases.
        for missing in 0..=4 {
            let mut blanks = [to_3; 4];
            if let Some(transition) = blanks.get_mut(missing) {
                *transition = STOP;
            }
            let mut parts = parts();
            let mut classes = *parts.classes;
            classes[usize::from(b'\n')] = 5;
            parts.classes = Box::leak(Box::new(classes));
            let mut transitions = parts.transitions.to_vec();
            let row_3 = 3 << parts.row_shift;
            for (at, transition) in [1, 5, row_3 | 1, row_3 | 5].into_iter().zip(blanks) {
                transitions[at] = transition;
            }
            parts.transitions = Table::leak(transitions);
            let table = LexTable::new(parts).unwrap();
            for blank in [" ", "\n", " \n", "\n "] {
                for count in 0..80 {
                    let source = blank.repeat(count) + ")";
                    let stops = |(at, byte): (usize, u8)| {
                        let case = 2 * usize::from(at > 0) + usize::from(byte == b'\n');
                        byte == b')' || blanks[case] == STOP
                    };
                    let end = source.bytes().enumerate().position(stops).unwrap();
                    let found = table.run(source.as_bytes(), 0, 0);
                    let found = (found.symbol, found.start, found.position);
                    assert_eq!(found, (NO_TOKEN, end, end), "{missing} {source:?}");
                }
            }
        }
    }

    #[test]
    fn new_rejects_what_run_must_not_read() {
        let rejects = |change: fn(&mut LexTableParts)| {
            let mut parts = parts();
            change(&mut parts);
            assert!(LexTable::new(parts).is_err());
        };
        rejects(|parts| parts.end_class = 8);
        rejects(|parts| parts.row_shift = 2);
        rejects(|parts| parts.transitions = parts.transitions.slice(1..));
        rejects(|parts| parts.wide_sets = parts.wide_sets.slice(1..));
        rejects(|parts| parts.wide_offsets = parts.wide_offsets.slice(..3));
        rejects(|parts| parts.wide_ranges = parts.wide_ranges.slice(1..));
        rejects(|parts| {
            let mut transitions = parts.transitions.to_vec();
            transitions[2] = 5 << STATE_SHIFT;
            parts.transitions = Table::leak(transitions);
        });
        rejects(|parts| {
            // State 2 accepts a token, which the transition must say.
            let mut transitions = parts.transitions.to_vec();
            transitions[2] = 2 << STATE_SHIFT;
            parts.transitions = Table::leak(transitions);
        });
    }
}
