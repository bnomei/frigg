//! Types whose names have been resolved.

use std::hash::{Hash, Hasher};
use std::sync::Arc;

use frigg_scip::{Key, Mixer, Name, Out, Written, stored, written};

use crate::ast::Primitive;
use crate::project::Named;

/// The names of a package or class, one after the other.
pub(crate) type Path = Arc<[Name]>;

stored! {
    /// Stands for the names of a path. Questions are kept by the million, and this is small.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub struct PathId { number: u64 }
}

/// Unlike other hashers, a [`Mixer`] gives the same in every version.
struct Numbers(Mixer);

impl Hasher for Numbers {
    fn write(&mut self, bytes: &[u8]) {
        self.0.bytes(bytes);
    }

    fn write_u64(&mut self, number: u64) {
        self.0.number(number);
    }

    fn finish(&self) -> u64 {
        self.0.finish()
    }
}

impl PathId {
    pub(crate) fn of(path: &[Name]) -> Self {
        let mut numbers = Numbers(Mixer::new(0));
        path.iter().for_each(|name| name.hash(&mut numbers));
        Self {
            number: numbers.finish(),
        }
    }

    /// A name behind a path.
    pub(crate) fn at(path: &[Name], name: Name) -> Self {
        let mut numbers = Numbers(Mixer::new(0));
        let names = path.iter().chain([&name]);
        names.for_each(|name| name.hash(&mut numbers));
        Self {
            number: numbers.finish(),
        }
    }
}

/// Types with more parts than this are not followed. `A<A<..>, A<..>>` can grow without end.
const MAX_SIZE: u32 = 120;

written! {
    /// Which type arguments stand for more than one type: `out T` and `? extends T`, or `in T` and
    /// `? super T`. Both together say that nobody knows it. There is one bit for each, and later
    /// ones than the 32nd are not noted.
    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
    pub struct Wild {
        pub outs: u32,
        pub ins: u32,
    }
}

impl Wild {
    /// That of only one argument.
    pub(crate) fn at(self, index: usize) -> Self {
        let bit = |bits: u32| bits.checked_shr(index as u32).unwrap_or(0) & 1;
        Self {
            outs: bit(self.outs),
            ins: bit(self.ins),
        }
    }

    /// Notes what [`Self::at`] says for an argument.
    pub(crate) fn add(&mut self, index: usize, own: Self) {
        let bit = |bit: u32| bit.checked_shl(index as u32).unwrap_or(0);
        self.outs |= bit(own.outs);
        self.ins |= bit(own.ins);
    }
}

/// The parts of a type. Without parts it takes no memory.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct Args(Option<Arc<Parts>>);

#[derive(Debug, Clone)]
struct Parts {
    size: u32,
    /// Two types can be equal without this, because Java and Kotlin say it in different places.
    wild: Wild,
    all: Box<[Ty]>,
}

impl PartialEq for Parts {
    fn eq(&self, other: &Self) -> bool {
        self.size == other.size && self.all == other.all
    }
}

impl Eq for Parts {}

impl Hash for Parts {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.all.hash(state);
    }
}

/// Finds what stands for a type parameter.
type Finder<'a> = &'a dyn Fn(Key) -> Option<(Ty, Wild)>;

impl Args {
    pub(crate) const NONE: Self = Self(None);

    /// Returns `None` if there are too many parts.
    pub(crate) fn new(parts: impl IntoIterator<Item = Ty>) -> Option<Self> {
        let all = parts.into_iter().collect::<Box<[Ty]>>();
        if all.is_empty() {
            return Some(Self::NONE);
        }
        let size = all.iter().map(Ty::size).sum::<u32>();
        let wild = Wild::default();
        (size <= MAX_SIZE).then(|| Self(Some(Arc::new(Parts { size, wild, all }))))
    }

    pub(crate) fn wild(&self) -> Wild {
        self.0.as_ref().map_or(Wild::default(), |parts| parts.wild)
    }

    pub(crate) fn with_wild(mut self, wild: Wild) -> Self {
        if let Some(parts) = self.0.as_mut().filter(|parts| parts.wild != wild) {
            Arc::make_mut(parts).wild = wild;
        }
        self
    }

    pub(crate) fn as_slice(&self) -> &[Ty] {
        self.0.as_ref().map_or(&[], |parts| &parts.all)
    }

    pub(crate) fn get(&self, index: usize) -> Option<&Ty> {
        self.as_slice().get(index)
    }

    pub(crate) fn len(&self) -> usize {
        self.as_slice().len()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_none()
    }

    pub(crate) fn size(&self) -> u32 {
        self.0.as_ref().map_or(0, |parts| parts.size)
    }

    fn put(&self, by: Finder<'_>) -> Option<Self> {
        let mut wild = self.wild();
        let parts = self.as_slice().iter().enumerate();
        let parts = parts.map(|(index, part)| match part {
            Ty::Parameter(key) => match by(*key) {
                // With `T` for `? extends A`, `List<T>` is like `List<? extends A>`.
                Some((ty, own)) => {
                    wild.add(index, own);
                    ty
                }
                None => part.clone(),
            },
            _ => part.put(by),
        });
        let parts = parts.collect::<Vec<_>>();
        Some(Self::new(parts)?.with_wild(wild))
    }

    /// Puts type arguments in the place of parameters. Without arguments, nothing is known about
    /// the parameters.
    pub(crate) fn with(&self, parameters: &[Named], args: &Self) -> Self {
        self.put(&|key| bound_to(parameters, args, key))
            .unwrap_or_default()
    }
}

impl Written for Args {
    fn write(&self, out: &mut Out) {
        self.as_slice().write(out);
        if self.wild() != Wild::default() {
            self.wild().write(out);
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub enum Ty {
    /// Nothing is known. It can be any type.
    #[default]
    Unknown,
    Null,
    /// The type of `return` and `throw`, which have no value.
    Nothing,
    Void,
    Primitive(Primitive),
    /// Without parts it stands for a class without parameters, or for one that leaves them out.
    Class(Key, Args),
    /// A class that is not in the project. A single name says that its package is not known.
    Outside(Path, Args),
    Array(Args),
    /// A Kotlin function: its parameters, and the result as the last part. What it takes as
    /// `context(..)` comes first, then its receiver.
    Function {
        contexts: u8,
        has_receiver: bool,
        parts: Args,
    },
    /// A type parameter.
    Parameter(Key),
    /// All of these at once.
    All(Args),
}

impl Written for Ty {
    fn write(&self, out: &mut Out) {
        match self {
            Self::Unknown => 0u8.write(out),
            Self::Null => 1u8.write(out),
            Self::Nothing => 2u8.write(out),
            Self::Void => 3u8.write(out),
            Self::Primitive(primitive) => (4u8, *primitive).write(out),
            Self::Class(key, args) => (5u8, *key, args).write(out),
            Self::Outside(path, args) => (6u8, path, args).write(out),
            Self::Array(args) => (7u8, args).write(out),
            Self::Function {
                contexts,
                has_receiver,
                parts,
            } => (8u8, (*contexts, *has_receiver), parts).write(out),
            Self::Parameter(key) => (9u8, *key).write(out),
            Self::All(args) => (10u8, args).write(out),
        }
    }
}

impl Ty {
    pub(crate) fn size(&self) -> u32 {
        1 + self.parts().map_or(0, Args::size)
    }

    fn parts(&self) -> Option<&Args> {
        match self {
            Self::Class(_, parts)
            | Self::Outside(_, parts)
            | Self::Array(parts)
            | Self::Function { parts, .. }
            | Self::All(parts) => Some(parts),
            _ => None,
        }
    }

    pub(crate) fn class(key: Key, parts: impl IntoIterator<Item = Self>) -> Self {
        Args::new(parts).map_or(Self::Unknown, |parts| Self::Class(key, parts))
    }

    pub(crate) fn array(element: Self) -> Self {
        Args::new([element]).map_or(Self::Unknown, Self::Array)
    }

    /// `Array<out T>`, or something that also is an `Array<T>`.
    pub(crate) fn array_like(element: Self, is_both: bool) -> Self {
        let ins = is_both.into();
        let wild = Wild { outs: 1, ins };
        let element = Args::new([element]);
        element.map_or(Self::Unknown, |args| Self::Array(args.with_wild(wild)))
    }

    /// `Array` with these type arguments.
    pub(crate) fn array_of(args: &Args) -> Self {
        let element = Args::new([args.get(0).cloned().unwrap_or_default()]);
        let wild = args.wild().at(0);
        element.map_or(Self::Unknown, |element| {
            Self::Array(element.with_wild(wild))
        })
    }

    pub(crate) fn function(has_receiver: bool, parts: impl IntoIterator<Item = Self>) -> Self {
        let function = |parts| Self::Function {
            contexts: 0,
            has_receiver,
            parts,
        };
        Args::new(parts).map_or(Self::Unknown, function)
    }

    /// How many parameters of a function are for `context(..)`, so that a call does not show them.
    pub(crate) fn contexts(&self) -> usize {
        match self {
            Self::Function { contexts, .. } => usize::from(*contexts),
            _ => 0,
        }
    }

    /// Something that has all of these types.
    pub(crate) fn all(types: impl IntoIterator<Item = Self>) -> Self {
        let mut all = Vec::<Self>::new();
        for ty in types {
            for part in ty.each() {
                if all.len() > MAX_SIZE as usize {
                    return Self::Unknown;
                }
                if !all.contains(part) {
                    all.push(part.clone());
                }
            }
        }
        match all.len() {
            0 => Self::Unknown,
            1 => all.swap_remove(0),
            _ => Args::new(all).map_or(Self::Unknown, Self::All),
        }
    }

    pub(crate) fn is_unknown(&self) -> bool {
        matches!(self, Self::Unknown)
    }

    /// Whether nothing in it is unknown.
    pub(crate) fn is_complete(&self) -> bool {
        let mut parts = self.parts().map_or(&[][..], Args::as_slice).iter();
        !self.is_unknown() && parts.all(Self::is_complete)
    }

    /// The parts of a type that is several at once.
    pub(crate) fn each(&self) -> &[Self] {
        match self {
            Self::All(parts) => parts.as_slice(),
            only => std::slice::from_ref(only),
        }
    }

    /// Puts other types in the place of type parameters. `by` returns `None` for those that stay.
    pub(crate) fn replace(&self, by: &dyn Fn(Key) -> Option<Self>) -> Self {
        self.put(&|key| Some((by(key)?, Wild::default())))
    }

    fn put(&self, by: Finder<'_>) -> Self {
        if let Self::Parameter(key) = self {
            return by(*key).map_or_else(|| self.clone(), |(ty, _)| ty);
        }
        let Some(parts) = self.parts().filter(|parts| !parts.is_empty()) else {
            return self.clone();
        };
        if let Self::All(parts) = self {
            return Self::all(parts.as_slice().iter().map(|part| part.put(by)));
        }
        let Some(parts) = parts.put(by) else {
            return Self::Unknown;
        };
        match self {
            Self::Class(key, _) => Self::Class(*key, parts),
            Self::Outside(path, _) => Self::Outside(path.clone(), parts),
            Self::Array(_) => Self::Array(parts),
            Self::Function {
                contexts,
                has_receiver,
                ..
            } => Self::Function {
                contexts: *contexts,
                has_receiver: *has_receiver,
                parts,
            },
            _ => self.clone(),
        }
    }

    /// Puts type arguments in the place of the parameters of a class.
    pub(crate) fn with(&self, parameters: &[Named], args: &Args) -> Self {
        if parameters.is_empty() {
            return self.clone();
        }
        self.put(&|key| bound_to(parameters, args, key))
    }

    /// Whether a type parameter for which `is_wanted` holds is somewhere in it.
    pub(crate) fn mentions(&self, is_wanted: &dyn Fn(Key) -> bool) -> bool {
        match self {
            Self::Parameter(key) => is_wanted(*key),
            _ => self.parts().is_some_and(|parts| {
                let mut parts = parts.as_slice().iter();
                parts.any(|part| part.mentions(is_wanted))
            }),
        }
    }
}

fn bound_to(parameters: &[Named], args: &Args, key: Key) -> Option<(Ty, Wild)> {
    let index = parameters
        .iter()
        .position(|parameter| parameter.key == key)?;
    Some((
        args.get(index).cloned().unwrap_or_default(),
        args.wild().at(index),
    ))
}

written! {
    /// Whether a value of Kotlin code can be `null`.
    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
    pub enum Null {
        Never,
        #[default]
        Unknown,
        Can,
    }
}

/// An answer that can depend on something unknown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Likely {
    No,
    Maybe,
    Yes,
}

impl Likely {
    pub(crate) fn and(self, other: Self) -> Self {
        self.min(other)
    }

    pub(crate) fn or(self, other: Self) -> Self {
        self.max(other)
    }

    pub(crate) fn when(is_true: bool) -> Self {
        if is_true { Self::Yes } else { Self::No }
    }
}
