//! Compiles lexer transitions into ASCII classes and shared non-ASCII range tables.
//! The first matching rule wins, preserving the order of tests in the generated C lexer.

use std::collections::{BTreeSet, HashMap};

use crate::Result;
use crate::lexer::{CharacterSet, Condition, LexState, Lexer};

// Match the transition encoding in `frigg-syntax-tables`: the low two bits
// describe skipping this character and accepting in the destination state.
const STOP: u16 = u16::MAX;
const SKIP: u16 = 1;
const ACCEPT: u16 = 2;
const STATE_SHIFT: u32 = 2;
const NO_TOKEN: u16 = u16::MAX;
/// The character where the file is not UTF-8.
const DECODE_ERROR: i32 = -1;
const LAST_CHARACTER: i32 = 0x10_ffff;
/// Stands for `DECODE_ERROR`, after all characters.
const INVALID: u32 = 0x11_0000;

pub(crate) struct LexTable {
    pub(crate) classes: [u8; 128],
    pub(crate) end_class: u8,
    pub(crate) row_shift: u8,
    pub(crate) transitions: Vec<u16>,
    pub(crate) accept: Vec<u16>,
    pub(crate) wide_sets: Vec<u16>,
    pub(crate) wide_offsets: Vec<u32>,
    /// First character, last character and transition.
    pub(crate) wide_ranges: Vec<(u32, u32, u16)>,
}

impl LexTable {
    pub(crate) fn new(lexer: &Lexer, sets: &[CharacterSet]) -> Result<Self> {
        let missing = LexState::default();
        let states: Vec<&LexState> = lexer
            .states
            .iter()
            .map(|state| state.as_ref().unwrap_or(&missing))
            .collect();
        if states.len() > usize::from(STOP >> STATE_SHIFT) {
            return Err(format!("{} lex states are too many", states.len()));
        }
        let next = |state: &LexState, character: i32, end: bool| {
            let transition = state
                .transitions
                .iter()
                .find(|transition| holds(&transition.condition, character, end, sets));
            transition.map_or(STOP, |transition| {
                let accepts = states[usize::from(transition.state)].accept.is_some();
                (transition.state << STATE_SHIFT)
                    | (u16::from(transition.skip) * SKIP)
                    | (u16::from(accepts) * ACCEPT)
            })
        };

        // ASCII and EOF share a class only when every state gives them identical transitions.
        let columns: Vec<Vec<u16>> = (0..=128)
            .map(|column| match column {
                128 => states.iter().map(|state| next(state, 0, true)).collect(),
                _ => states
                    .iter()
                    .map(|state| next(state, column, false))
                    .collect(),
            })
            .collect();
        let mut distinct: Vec<&Vec<u16>> = Vec::new();
        let mut class_of = Vec::new();
        for column in &columns {
            let class = distinct.iter().position(|other| *other == column);
            class_of.push(class.unwrap_or_else(|| {
                distinct.push(column);
                distinct.len() - 1
            }) as u8);
        }
        let row = distinct.len().next_power_of_two();
        let mut transitions = Vec::with_capacity(states.len() * row);
        for state in 0..states.len() {
            transitions.extend(distinct.iter().map(|column| column[state]));
            transitions.resize((state + 1) * row, STOP);
        }

        let mut wide_sets = Vec::new();
        let mut wide_offsets = vec![0];
        let mut wide_ranges = Vec::new();
        let mut known = HashMap::new();
        for state in &states {
            let ranges = wide(state, sets, |character| next(state, character, false));
            let set = *known.entry(ranges).or_insert_with_key(|ranges| {
                wide_ranges.extend_from_slice(ranges);
                wide_offsets.push(wide_ranges.len() as u32);
                wide_offsets.len() as u16 - 2
            });
            wide_sets.push(set);
        }

        Ok(Self {
            classes: std::array::from_fn(|character| class_of[character]),
            end_class: class_of[128],
            row_shift: row.trailing_zeros() as u8,
            transitions,
            accept: states
                .iter()
                .map(|state| state.accept.unwrap_or(NO_TOKEN))
                .collect(),
            wide_sets,
            wide_offsets,
            wide_ranges,
        })
    }
}

/// The transitions of `state` for the characters after ASCII.
fn wide(
    state: &LexState,
    sets: &[CharacterSet],
    next: impl Fn(i32) -> u16,
) -> Vec<(u32, u32, u16)> {
    // `next` changes only where one of these ranges starts or has ended.
    let mut starts = BTreeSet::from([0x80]);
    for transition in &state.transitions {
        starts_of(&transition.condition, sets, &mut starts);
    }
    let starts: Vec<i32> = starts.range(0x80..=LAST_CHARACTER).copied().collect();
    let ends = starts[1..]
        .iter()
        .map(|start| start - 1)
        .chain([LAST_CHARACTER]);
    let mut ranges: Vec<(u32, u32, u16)> = Vec::new();
    let characters = starts
        .iter()
        .zip(ends)
        .map(|(start, end)| (*start as u32, end as u32, next(*start)));
    for (start, end, transition) in characters.chain([(INVALID, INVALID, next(DECODE_ERROR))]) {
        match ranges.last_mut() {
            _ if transition == STOP => {}
            Some((_, last, same)) if *same == transition && *last + 1 == start => *last = end,
            _ => ranges.push((start, end, transition)),
        }
    }
    ranges
}

fn starts_of(condition: &Condition, sets: &[CharacterSet], starts: &mut BTreeSet<i32>) {
    let mut range = |start: i32, end: i32| starts.extend([start, end.saturating_add(1)]);
    match condition {
        Condition::Eof | Condition::NotEof => {}
        Condition::In(start, end) | Condition::NotIn(start, end) => range(*start, *end),
        Condition::Set(set) => {
            for [start, end] in &sets[*set].ranges {
                range(*start, *end);
            }
        }
        Condition::All(terms) | Condition::Any(terms) => {
            for term in terms {
                starts_of(term, sets, starts);
            }
        }
    }
}

fn holds(condition: &Condition, character: i32, end: bool, sets: &[CharacterSet]) -> bool {
    match condition {
        Condition::Eof => end,
        Condition::NotEof => !end,
        Condition::In(first, last) => (*first..=*last).contains(&character),
        Condition::NotIn(first, last) => !(*first..=*last).contains(&character),
        Condition::Set(set) => {
            let ranges = &sets[*set].ranges;
            let after = ranges.partition_point(|[first, _]| *first <= character);
            after > 0 && character <= ranges[after - 1][1]
        }
        Condition::All(terms) => terms.iter().all(|term| holds(term, character, end, sets)),
        Condition::Any(terms) => terms.iter().any(|term| holds(term, character, end, sets)),
    }
}
