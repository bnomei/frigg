//! Which files cannot contain a searched text, without reading them.
//!
//! Most searches look for a word that few files have. For every searched file a bit set of its
//! three-byte pieces is kept, ignoring case. A search reads a file only if all pieces of the text may
//! be in it, or if the file has changed. A large file has such a set for each block of lines, and only
//! the blocks that may match are read.

use memchr::memmem;
use regex_syntax::hir::{Class, Hir, HirKind};

mod store;

pub(super) use store::{FilePiecesStore, KeptPieces, Known, KnownBlocks, settled_before};

/// Bits of the largest set.
const MAX_BITS: usize = 1 << 16;
/// A set is halved while less than one bit in this many is set, so that few pieces are in it by
/// accident.
const BITS_PER_PIECE: usize = 2;

/// What a text needs that matches a pattern.
#[derive(Debug, Clone)]
pub(super) enum Needed {
    /// Numbers of pieces, all of them.
    Pieces(Box<[u16]>),
    All(Vec<Needed>),
    Any(Vec<Needed>),
}

impl Needed {
    /// `None` when a file without any known piece can match.
    pub(super) fn by_text(text: &str) -> Option<Self> {
        // Decoding puts this character in place of bytes that are not UTF-8.
        if text.contains('\u{fffd}') {
            return None;
        }
        let mut pieces = Vec::new();
        for_each_piece(&fold_case(text.as_bytes()), |piece| pieces.push(piece));
        pieces.sort_unstable();
        pieces.dedup();
        (!pieces.is_empty()).then(|| Self::Pieces(pieces.into()))
    }

    /// `None` when a file without any known piece can match.
    pub(super) fn by_regex(hir: &Hir) -> Option<Self> {
        match hir.kind() {
            HirKind::Capture(capture) => Self::by_regex(&capture.sub),
            HirKind::Repetition(repetition) if repetition.min > 0 => {
                Self::by_regex(&repetition.sub)
            }
            HirKind::Alternation(branches) => {
                let branches = branches.iter().map(Self::by_regex);
                branches.collect::<Option<Vec<_>>>().map(Self::Any)
            }
            HirKind::Concat(parts) => {
                let mut needed = Vec::new();
                let mut text = String::new();
                for part in parts {
                    if push_text(part, &mut text) {
                        continue;
                    }
                    // The end of a line or word is between two characters, not one itself.
                    if !matches!(part.kind(), HirKind::Look(_)) {
                        needed.extend(Self::by_text(&std::mem::take(&mut text)));
                    }
                    needed.extend(Self::by_regex(part));
                }
                needed.extend(Self::by_text(&text));
                (!needed.is_empty()).then_some(Self::All(needed))
            }
            _ => {
                let mut text = String::new();
                push_text(hir, &mut text);
                Self::by_text(&text)
            }
        }
    }

    pub(super) fn may_be_in(&self, bits: &[u64]) -> bool {
        match self {
            Self::Pieces(pieces) => pieces.iter().all(|piece| {
                let bit = usize::from(*piece) & (bits.len() * 64 - 1);
                bits[bit / 64] >> (bit % 64) & 1 == 1
            }),
            Self::All(needed) => needed.iter().all(|needed| needed.may_be_in(bits)),
            Self::Any(needed) => needed.iter().any(|needed| needed.may_be_in(bits)),
        }
    }
}

/// Adds the text that a part of a regex stands for, if it is one text in any case.
fn push_text(part: &Hir, text: &mut String) -> bool {
    match part.kind() {
        HirKind::Literal(literal) => {
            let literal = std::str::from_utf8(&literal.0);
            let literal = literal.ok().filter(|text| !text.contains('\u{fffd}'));
            text.push_str(literal.unwrap_or_default());
            literal.is_some()
        }
        HirKind::Class(Class::Unicode(class)) => {
            let chars = class.iter().flat_map(|range| range.start()..=range.end());
            let mut letter = None;
            for (count, found) in chars.enumerate() {
                let found = match found {
                    'ſ' => 's',
                    '\u{212a}' => 'k',
                    found => found.to_ascii_lowercase(),
                };
                if count > 3 || !found.is_ascii() || letter.is_some_and(|letter| letter != found) {
                    return false;
                }
                letter = Some(found);
            }
            text.extend(letter);
            letter.is_some()
        }
        _ => false,
    }
}

/// Two letters outside of ASCII match `s` and `k` in a regex that ignores case.
fn fold_case(text: &[u8]) -> Vec<u8> {
    let mut folded = Vec::with_capacity(text.len());
    let mut rest = text;
    while let Some(byte) = rest.first() {
        let (letter, length) = if rest.starts_with("ſ".as_bytes()) {
            (b's', 2)
        } else if rest.starts_with("\u{212a}".as_bytes()) {
            (b'k', 3)
        } else {
            (byte.to_ascii_lowercase(), 1)
        };
        folded.push(letter);
        rest = &rest[length..];
    }
    folded
}

fn for_each_piece(text: &[u8], mut visit: impl FnMut(u16)) {
    let lower = |byte: &u8| u32::from(byte.to_ascii_lowercase());
    let [first, second, rest @ ..] = text else {
        return;
    };
    let mut piece = lower(first) << 8 | lower(second);
    for byte in rest {
        piece = (piece << 8 | lower(byte)) & 0x00ff_ffff;
        visit((piece.wrapping_mul(0x9e37_79b1) >> 16) as u16);
    }
}

/// Memory to collect the pieces of one text after the other.
pub(super) struct PieceSet(Box<[u64; MAX_BITS / 64]>);

impl PieceSet {
    pub(super) fn new() -> Self {
        Self(Box::new([0; MAX_BITS / 64]))
    }

    /// Returns the pieces of a text in as few words as they need.
    pub(super) fn of(&mut self, text: &[u8]) -> Box<[u64]> {
        let mut add = |text: &[u8]| {
            for_each_piece(text, |piece| {
                let bit = usize::from(piece);
                self.0[bit / 64] |= 1 << (bit % 64);
            });
        };
        if memmem::find(text, "ſ".as_bytes()).is_some()
            || memmem::find(text, "\u{212a}".as_bytes()).is_some()
        {
            add(&fold_case(text));
        } else {
            add(text);
        }
        let count = |bits: &[u64]| {
            bits.iter()
                .map(|word| word.count_ones() as usize)
                .sum::<usize>()
        };
        let mut length = self.0.len();
        while length > 1 && count(&self.0[..length]) * BITS_PER_PIECE * 2 <= length * 64 {
            length /= 2;
            let (low, high) = self.0[..length * 2].split_at_mut(length);
            low.iter_mut()
                .zip(high)
                .for_each(|(low, high)| *low |= *high);
        }
        let bits = Box::from(&self.0[..length]);
        self.0.fill(0);
        bits
    }
}
