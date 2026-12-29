//! Values as bytes: to keep them for the next run, and to tell whether they are still the same.
//!
//! The bytes come back from a file that anybody could have written. Reading takes no more time and
//! memory than there are bytes, and returns `None` for everything that writing does not produce.

use std::rc::Rc;
use std::sync::Arc;

/// How deep values can contain others. The threads of a run have a stack that is large enough.
const MAX_DEPTH: u32 = 1_000;

/// Mixes values into 64 bits.
///
/// Usually an answer is [`Written`], and nobody has to mix it. This is for a language that looks at
/// the whole project once and then answers with a number for what it found. The results are kept on
/// disk, so they do not depend on the version of a library.
#[derive(Debug, Clone, Copy)]
pub struct Mixer(u64);

impl Mixer {
    /// Another `start` gives other results.
    pub fn new(start: u64) -> Self {
        let mut mixer = Self(0x243f_6a88_85a3_08d3);
        mixer.number(start);
        mixer
    }

    pub fn number(&mut self, value: u64) {
        let mixed = u128::from(self.0 ^ value ^ 0xa076_1d64_78bd_642f) * 0xe703_7ed1_a0b4_28db;
        self.0 = (mixed as u64) ^ (mixed >> 64) as u64;
    }

    pub fn bytes(&mut self, bytes: &[u8]) {
        self.number(bytes.len() as u64);
        let (words, rest) = bytes.as_chunks::<8>();
        for word in words {
            self.number(u64::from_le_bytes(*word));
        }
        if !rest.is_empty() {
            let mut word = [0; 8];
            word[..rest.len()].copy_from_slice(rest);
            self.number(u64::from_le_bytes(word));
        }
    }

    pub fn finish(mut self) -> u64 {
        self.number(0);
        self.0
    }
}

pub(crate) fn hash_bytes(bytes: &[u8]) -> u64 {
    let mut mixer = Mixer::new(0);
    mixer.bytes(bytes);
    mixer.finish()
}

/// A name in 64 bits, for comparing it and looking it up.
///
/// It is the same in every run and in every file, and nothing has to know the name before. The text
/// cannot be read from it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Name(pub(crate) u64);

impl Name {
    pub fn of(text: &str) -> Self {
        Self(hash_bytes(text.as_bytes()))
    }
}

/// Collects bytes up to a limit. What comes after it is left out, so that values which contain
/// others several times cannot grow without end.
#[derive(Debug)]
pub struct Out {
    pub(crate) bytes: Vec<u8>,
    limit: usize,
    is_cut: bool,
    depth: u32,
}

/// The state and individual values use the same variable-length integers.
pub(crate) fn number_bytes(mut value: u64, bytes: &mut [u8; 10]) -> &[u8] {
    let mut length = 0;
    while value >= 0x80 {
        bytes[length] = value as u8 | 0x80;
        length += 1;
        value >>= 7;
    }
    bytes[length] = value as u8;
    &bytes[..=length]
}

impl Out {
    pub(crate) fn new(limit: usize) -> Self {
        Self {
            bytes: Vec::new(),
            limit,
            is_cut: false,
            depth: 0,
        }
    }

    /// The bytes, or `None` if they were too many.
    pub(crate) fn finish(self) -> Option<Vec<u8>> {
        (!self.is_cut).then_some(self.bytes)
    }

    fn put(&mut self, bytes: &[u8]) {
        if self.is_cut || self.limit - self.bytes.len() < bytes.len() {
            self.is_cut = true;
        } else {
            self.bytes.extend_from_slice(bytes);
        }
    }

    #[doc(hidden)]
    pub fn number(&mut self, value: u64) {
        self.put(number_bytes(value, &mut [0; 10]));
    }

    /// Writes something that can contain itself. Nothing more is looked at after the limit.
    fn inside(&mut self, write: impl FnOnce(&mut Self)) {
        self.is_cut |= self.depth == MAX_DEPTH;
        if !self.is_cut {
            self.depth += 1;
            write(self);
            self.depth -= 1;
        }
    }
}

/// Takes values from the front of some bytes.
#[derive(Debug, Clone, Copy)]
pub struct In<'a> {
    pub(crate) bytes: &'a [u8],
    depth: u32,
    /// How many more bytes of memory the values can take.
    pub(crate) memory: usize,
}

impl<'a> In<'a> {
    pub(crate) fn new(bytes: &'a [u8]) -> Self {
        Self::with_memory(bytes, usize::MAX)
    }

    /// Reads only values that take no more memory than this. One byte can stand for a value that
    /// takes a hundred.
    pub(crate) fn with_memory(bytes: &'a [u8], memory: usize) -> Self {
        Self {
            bytes,
            depth: 0,
            memory,
        }
    }

    /// Counts the memory of a value, with what the allocator needs for it.
    fn take<T>(&mut self, allocator: usize) -> Option<()> {
        self.memory = self.memory.checked_sub(size_of::<T>() + allocator)?;
        Some(())
    }

    #[doc(hidden)]
    pub fn number(&mut self) -> Option<u64> {
        let mut value = 0;
        for shift in (0..64).step_by(7) {
            let (first, rest) = self.bytes.split_first()?;
            self.bytes = rest;
            value |= u64::from(first & 0x7f) << shift;
            if first & 0x80 == 0 {
                return Some(value);
            }
        }
        None
    }

    pub(crate) fn word(&mut self) -> Option<u64> {
        let (word, rest) = self.bytes.split_first_chunk::<8>()?;
        self.bytes = rest;
        Some(u64::from_le_bytes(*word))
    }

    pub(crate) fn slice(&mut self) -> Option<&'a [u8]> {
        let count = usize::try_from(self.number()?).ok()?;
        let (taken, rest) = self.bytes.split_at_checked(count)?;
        self.bytes = rest;
        Some(taken)
    }

    pub(crate) fn text(&mut self) -> Option<&'a str> {
        std::str::from_utf8(self.slice()?).ok()
    }

    /// Reads something that can contain itself.
    fn inside<T>(&mut self, read: impl FnOnce(&mut Self) -> Option<T>) -> Option<T> {
        self.depth += 1;
        let value = (self.depth <= MAX_DEPTH).then(|| read(self)).flatten();
        self.depth -= 1;
        value
    }

    /// How many values follow. Each of them has at least one byte.
    pub(crate) fn count(&mut self) -> Option<usize> {
        let count = usize::try_from(self.number()?).ok()?;
        (count <= self.bytes.len()).then_some(count)
    }

    fn all<T: Stored>(&mut self) -> Option<Vec<T>> {
        let count = self.count()?;
        // A damaged count must not take memory for values that are not there. In a value that is
        // complete, only longer lists take more memory than they need.
        let mut values = Vec::with_capacity(count.min(4096));
        for _ in 0..count {
            self.take::<T>(0)?;
            values.push(T::read(self)?);
        }
        Some(values)
    }
}

/// Something that can be compared with what it was in an earlier run.
///
/// [`written!`](crate::written) and [`stored!`](crate::stored) implement this for structs and
/// enums. Do not do it by hand: a part that is left out would keep files as they are although it
/// changed.
pub trait Written {
    fn write(&self, out: &mut Out);
}

/// Something that the next run can read. [`stored!`](crate::stored) implements it.
pub trait Stored: Written + Sized {
    fn read(from: &mut In<'_>) -> Option<Self>;
}

/// Defines structs and enums that can be compared between runs, but not read again. They can
/// contain references.
///
/// Fields of structs have names. Variants have nothing, one value, or fields with names.
#[macro_export]
macro_rules! written {
    () => {};
    (
        $(#[$meta:meta])*
        $vis:vis struct $name:ident $(<$life:lifetime>)? {
            $($(#[$field_meta:meta])* $field_vis:vis $field:ident: $ty:ty),+ $(,)?
        }
        $($rest:tt)*
    ) => {
        $(#[$meta])*
        $vis struct $name $(<$life>)? {
            $($(#[$field_meta])* $field_vis $field: $ty),+
        }

        impl $(<$life>)? $crate::Written for $name $(<$life>)? {
            fn write(&self, out: &mut $crate::Out) {
                let Self { $($field),+ } = self;
                $($crate::Written::write($field, out);)+
            }
        }

        $crate::written! { $($rest)* }
    };
    (
        $(#[$meta:meta])*
        $vis:vis enum $name:ident $(<$life:lifetime>)? {
            $(
                $(#[$variant_meta:meta])*
                $variant:ident
                $(($part:ty))?
                $({ $($(#[$field_meta:meta])* $field:ident: $ty:ty),+ $(,)? })?
            ),+ $(,)?
        }
        $($rest:tt)*
    ) => {
        $(#[$meta])*
        $vis enum $name $(<$life>)? {
            $(
                $(#[$variant_meta])*
                $variant
                $(($part))?
                $({ $($(#[$field_meta])* $field: $ty),+ })?
            ),+
        }

        impl $(<$life>)? $crate::Written for $name $(<$life>)? {
            fn write(&self, out: &mut $crate::Out) {
                enum Tag { $($variant),+ }
                match self {
                    $(Self::$variant $(($crate::first!(part $part)))? $({ $($field),+ })? => {
                        out.number(Tag::$variant as u64);
                        $($crate::Written::write($crate::first!(part $part), out);)?
                        $($($crate::Written::write($field, out);)+)?
                    })+
                }
            }
        }

        $crate::written! { $($rest)* }
    };
}

/// Defines structs and enums that the next run can read again.
///
/// Fields of structs have names. Variants have nothing, one value, or fields with names.
#[macro_export]
macro_rules! stored {
    () => {};
    (
        $(#[$meta:meta])*
        $vis:vis struct $name:ident {
            $($(#[$field_meta:meta])* $field_vis:vis $field:ident: $ty:ty),+ $(,)?
        }
        $($rest:tt)*
    ) => {
        $crate::written! {
            $(#[$meta])*
            $vis struct $name {
                $($(#[$field_meta])* $field_vis $field: $ty),+
            }
        }

        impl $crate::Stored for $name {
            fn read(from: &mut $crate::In<'_>) -> Option<Self> {
                Some(Self { $($field: $crate::Stored::read(from)?),+ })
            }
        }

        $crate::stored! { $($rest)* }
    };
    (
        $(#[$meta:meta])*
        $vis:vis enum $name:ident {
            $(
                $(#[$variant_meta:meta])*
                $variant:ident
                $(($part:ty))?
                $({ $($(#[$field_meta:meta])* $field:ident: $ty:ty),+ $(,)? })?
            ),+ $(,)?
        }
        $($rest:tt)*
    ) => {
        $crate::written! {
            $(#[$meta])*
            $vis enum $name {
                $(
                    $(#[$variant_meta])*
                    $variant
                    $(($part))?
                    $({ $($(#[$field_meta])* $field: $ty),+ })?
                ),+
            }
        }

        impl $crate::Stored for $name {
            fn read(from: &mut $crate::In<'_>) -> Option<Self> {
                enum Tag { $($variant),+ }
                let tag = from.number()?;
                $(if tag == Tag::$variant as u64 {
                    return Some(Self::$variant
                        $((<$part as $crate::Stored>::read(from)?))?
                        $({ $($field: $crate::Stored::read(from)?),+ })?);
                })+
                None
            }
        }

        $crate::stored! { $($rest)* }
    };
}

#[doc(hidden)]
#[macro_export]
macro_rules! first {
    ($first:ident $($rest:tt)*) => {
        $first
    };
}

macro_rules! numbers {
    ($($ty:ty),+) => {
        $(impl Written for $ty {
            fn write(&self, out: &mut Out) {
                out.number(*self as u64);
            }
        }

        impl Stored for $ty {
            fn read(from: &mut In<'_>) -> Option<Self> {
                from.number()?.try_into().ok()
            }
        })+
    };
}

numbers!(u8, u16, u32, u64, usize);

impl Written for i64 {
    fn write(&self, out: &mut Out) {
        out.number(((self << 1) ^ (self >> 63)) as u64);
    }
}

impl Stored for i64 {
    fn read(from: &mut In<'_>) -> Option<Self> {
        let value = from.number()?;
        Some((value >> 1) as i64 ^ -((value & 1) as i64))
    }
}

impl Written for i32 {
    fn write(&self, out: &mut Out) {
        i64::from(*self).write(out);
    }
}

impl Stored for i32 {
    fn read(from: &mut In<'_>) -> Option<Self> {
        i64::read(from)?.try_into().ok()
    }
}

impl Written for bool {
    fn write(&self, out: &mut Out) {
        out.number(u64::from(*self));
    }
}

impl Stored for bool {
    fn read(from: &mut In<'_>) -> Option<Self> {
        match from.number()? {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }
}

impl Written for Name {
    fn write(&self, out: &mut Out) {
        out.put(&self.0.to_le_bytes());
    }
}

impl Stored for Name {
    fn read(from: &mut In<'_>) -> Option<Self> {
        from.word().map(Self)
    }
}

impl Written for str {
    fn write(&self, out: &mut Out) {
        out.number(self.len() as u64);
        out.put(self.as_bytes());
    }
}

impl<T: Written> Written for [T] {
    fn write(&self, out: &mut Out) {
        out.number(self.len() as u64);
        for value in self {
            out.inside(|out| value.write(out));
        }
    }
}

impl<T: Written> Written for Vec<T> {
    fn write(&self, out: &mut Out) {
        self.as_slice().write(out);
    }
}

impl<T: Stored> Stored for Vec<T> {
    fn read(from: &mut In<'_>) -> Option<Self> {
        from.inside(In::all)
    }
}

impl Written for String {
    fn write(&self, out: &mut Out) {
        self.as_str().write(out);
    }
}

impl Stored for String {
    fn read(from: &mut In<'_>) -> Option<Self> {
        from.text().map(Self::from)
    }
}

impl<T: Written> Written for Option<T> {
    fn write(&self, out: &mut Out) {
        self.is_some().write(out);
        if let Some(value) = self {
            value.write(out);
        }
    }
}

impl<T: Stored> Stored for Option<T> {
    fn read(from: &mut In<'_>) -> Option<Self> {
        Some(match bool::read(from)? {
            true => Some(T::read(from)?),
            false => None,
        })
    }
}

/// Things that stand for the value in them.
macro_rules! pointers {
    ($($pointer:ident),+) => {
        $(impl<T: Written + ?Sized> Written for $pointer<T> {
            fn write(&self, out: &mut Out) {
                out.inside(|out| (**self).write(out));
            }
        }

        impl<T: Stored> Stored for $pointer<T> {
            fn read(from: &mut In<'_>) -> Option<Self> {
                from.take::<T>(16)?;
                from.inside(T::read).map(Self::new)
            }
        }

        impl<T: Stored> Stored for $pointer<[T]> {
            fn read(from: &mut In<'_>) -> Option<Self> {
                from.inside(In::all).map(Self::from)
            }
        }

        impl Stored for $pointer<str> {
            fn read(from: &mut In<'_>) -> Option<Self> {
                from.text().map(Self::from)
            }
        })+
    };
}

pointers!(Box, Rc, Arc);

impl<T: Written + ?Sized> Written for &T {
    fn write(&self, out: &mut Out) {
        out.inside(|out| (**self).write(out));
    }
}

macro_rules! tuples {
    ($($($name:ident $number:tt),+;)+) => {
        $(impl<$($name: Written),+> Written for ($($name,)+) {
            fn write(&self, out: &mut Out) {
                $(self.$number.write(out);)+
            }
        }

        impl<$($name: Stored),+> Stored for ($($name,)+) {
            fn read(from: &mut In<'_>) -> Option<Self> {
                Some(($($name::read(from)?,)+))
            }
        })+
    };
}

tuples! {
    A 0, B 1;
    A 0, B 1, C 2;
}

#[cfg(test)]
mod tests {
    use super::*;

    stored! {
        /// Uses everything that the macro can do.
        #[derive(Debug, Clone, PartialEq)]
        struct Item {
            /// With a comment.
            pub name: Box<str>,
            parts: Vec<Part>,
            range: (u32, i64),
            of: Option<Name>,
        }

        #[derive(Debug, Clone, PartialEq)]
        enum Part {
            Empty,
            Inner(Box<Part>),
            Named { is_public: bool, items: Vec<Item> },
        }
    }

    fn bytes(value: &impl Written) -> Vec<u8> {
        let mut out = Out::new(usize::MAX);
        value.write(&mut out);
        out.finish().expect("there is no limit")
    }

    fn item() -> Item {
        Item {
            name: "größe".into(),
            parts: vec![
                Part::Empty,
                Part::Inner(Box::new(Part::Inner(Box::new(Part::Empty)))),
                Part::Named {
                    is_public: true,
                    items: vec![Item {
                        name: "".into(),
                        parts: Vec::new(),
                        range: (u32::MAX, i64::MIN),
                        of: None,
                    }],
                },
            ],
            range: (300, -7),
            of: Some(Name::of("other")),
        }
    }

    #[test]
    fn what_was_written_is_read_again() {
        let bytes = bytes(&item());
        let mut from = In::new(&bytes);
        assert_eq!(Item::read(&mut from), Some(item()));
        assert!(from.bytes.is_empty());
        for end in 0..bytes.len() {
            assert_eq!(Item::read(&mut In::new(&bytes[..end])), None, "{end}");
        }
    }

    #[test]
    fn every_part_counts() {
        let same = bytes(&item());
        let change = |change: &dyn Fn(&mut Item)| {
            let mut item = item();
            change(&mut item);
            bytes(&item)
        };
        assert_ne!(change(&|item| item.name = "grösse".into()), same);
        assert_ne!(change(&|item| item.range.0 = 301), same);
        assert_ne!(change(&|item| item.range.1 = 7), same);
        assert_ne!(change(&|item| item.of = None), same);
        assert_ne!(change(&|item| item.parts.swap(0, 1)), same);
        assert_ne!(
            change(&|item| item.parts[1] = Part::Inner(Box::new(Part::Empty))),
            same
        );
    }

    #[test]
    fn bytes_cannot_claim_more_than_they_have() {
        let mut claims = Vec::new();
        claims.push(0);
        // The number of parts.
        claims.extend([0xff, 0xff, 0xff, 0xff, 0x7f]);
        claims.extend([0; 100]);
        assert_eq!(Item::read(&mut In::new(&claims)), None);

        // One part in another, again and again.
        let nested = |depth: usize| {
            let mut nested = vec![1; depth];
            nested.push(0);
            nested
        };
        assert!(Part::read(&mut In::new(&nested(900))).is_some());
        assert_eq!(Part::read(&mut In::new(&nested(1_100))), None);
        assert_eq!(Part::read(&mut In::new(&nested(1_000_000))), None);
    }

    #[test]
    fn a_value_that_grows_when_it_is_written_is_cut() {
        written! {
            struct Twice { one: Option<Arc<Twice>>, other: Option<Arc<Twice>> }
        }
        let mut value = None;
        for _ in 0..200 {
            value = Some(Arc::new(Twice {
                one: value.clone(),
                other: value,
            }));
        }
        let mut out = Out::new(10_000);
        value.write(&mut out);
        assert_eq!(out.finish(), None);
    }
}
