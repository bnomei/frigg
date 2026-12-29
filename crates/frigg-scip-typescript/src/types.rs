//! Types as values that can be compared by number.

use std::cell::Cell;
use std::rc::Rc;

use frigg_scip::{Budget, Name};
use rustc_hash::FxHashMap;

use crate::checker::{At, Sym};
use crate::project::Space;

/// A type, by its number in [`Types`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct Ty(u32);

/// Types for type parameters, by the number of the list in [`Types`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Env(u32);

impl Env {
    pub(crate) const EMPTY: Self = Self(0);
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum Data {
    /// It could not be found out.
    Unknown,
    /// Something from outside that has nothing of the project in it.
    Outside,
    Any,
    /// `unknown`, which can be everything.
    Top,
    Never,
    Void,
    Undefined,
    Null,
    String,
    Number,
    Boolean,
    BigInt,
    Symbol,
    /// `object`.
    Object,
    True,
    False,
    Text(Name),
    Digits(Name),
    /// The symbol that a constant has and nothing else.
    Unique(At),
    /// An instance of a class or an interface, with its type arguments.
    Named(Sym, Rc<[Ty]>),
    /// An alias that was not looked into.
    Alias(Sym, Rc<[Ty]>),
    /// Any member of an enum.
    Enum(Sym),
    EnumMember(At),
    /// The value that a class, enum or namespace is itself.
    Value(Sym),
    Module(Space),
    /// An object type or an object.
    Members(At, Env),
    /// A function with all of its overloads.
    Function(Rc<[At]>, Env),
    /// A type parameter. A class or interface as one stands for `this`.
    Parameter(At),
    /// The flag says that a part stands for any number of them.
    Tuple(Rc<[(Ty, bool)]>),
    Union(Rc<[Ty]>),
    /// One of these, and nobody knows which. What all of them say is still certain.
    Choice(Rc<[Ty]>),
    Intersection(Rc<[Ty]>),
    /// The type at a place in the code that depends on type parameters, or a mapped type.
    Node(At, Env),
}

impl Data {
    /// How many entries the list in it has.
    fn len(&self) -> usize {
        match self {
            Self::Named(_, parts)
            | Self::Alias(_, parts)
            | Self::Union(parts)
            | Self::Choice(parts)
            | Self::Intersection(parts) => parts.len(),
            Self::Function(decls, _) => decls.len(),
            Self::Tuple(parts) => parts.len(),
            _ => 0,
        }
    }
}

/// What is found out for one file can take so many bytes. That is far more than files of people
/// need, but the budget for the work of a large file would allow gigabytes.
const MAX_KEPT: usize = 96 << 20;

/// All types that a file has to do with. They stay until the end.
#[derive(Debug)]
pub(crate) struct Types<'b> {
    budget: &'b Budget,
    /// How many bytes everything takes that stays.
    kept: Cell<usize>,
    data: Vec<Data>,
    /// The type parameters in a type that can be replaced, in order.
    free: Vec<Rc<[At]>>,
    numbers: FxHashMap<Data, Ty>,
    envs: Vec<Rc<[(At, Ty)]>>,
    env_numbers: FxHashMap<Rc<[(At, Ty)]>, Env>,
}

macro_rules! simple {
    ($($name:ident = $data:ident,)+) => {
        #[derive(Clone, Copy)]
        enum Simple { $($data),+ }

        impl Ty {
            $(pub(crate) const $name: Self = Self(Simple::$data as u32);)+
        }

        const SIMPLE: &[Data] = &[$(Data::$data),+];
    };
}

simple! {
    UNKNOWN = Unknown,
    OUTSIDE = Outside,
    ANY = Any,
    TOP = Top,
    NEVER = Never,
    VOID = Void,
    UNDEFINED = Undefined,
    NULL = Null,
    STRING = String,
    NUMBER = Number,
    BOOLEAN = Boolean,
    BIGINT = BigInt,
    SYMBOL = Symbol,
    OBJECT = Object,
    TRUE = True,
    FALSE = False,
}

impl<'b> Types<'b> {
    pub(crate) fn new(budget: &'b Budget) -> Self {
        let data = SIMPLE.to_vec();
        let numbers = data.iter().enumerate();
        let empty: Rc<[(At, Ty)]> = Rc::default();
        Self {
            budget,
            kept: Cell::new(0),
            numbers: numbers
                .map(|(number, data)| (data.clone(), Ty(number as u32)))
                .collect(),
            free: vec![Rc::default(); data.len()],
            data,
            envs: vec![Rc::clone(&empty)],
            env_numbers: std::iter::once((empty, Env::EMPTY)).collect(),
        }
    }

    /// Counts something that stays until the end. Without the space for it, the budget is spent.
    pub(crate) fn keep(&self, bytes: usize) -> bool {
        let kept = self.kept.get().saturating_add(bytes);
        self.kept.set(kept);
        let steps = if kept > MAX_KEPT {
            usize::MAX
        } else {
            bytes / 64
        };
        self.budget.spend(steps)
    }

    pub(crate) fn data(&self, ty: Ty) -> &Data {
        &self.data[ty.0 as usize]
    }

    /// The type parameters in a type that can be replaced, in order.
    pub(crate) fn free(&self, ty: Ty) -> &Rc<[At]> {
        &self.free[ty.0 as usize]
    }

    pub(crate) fn is_open(&self, ty: Ty) -> bool {
        !self.free(ty).is_empty()
    }

    /// A type with nothing that can be replaced.
    pub(crate) fn add(&mut self, data: Data) -> Ty {
        self.add_open(data, &[])
    }

    /// A type with these parameters in it, in any order.
    pub(crate) fn add_open(&mut self, data: Data, free: &[At]) -> Ty {
        let length = data.len();
        if !self.budget.spend(length / 8 + 1) {
            return Ty::UNKNOWN;
        }
        if let Some(ty) = self.numbers.get(&data) {
            return *ty;
        }
        let mut free = free.to_vec();
        free.sort_unstable();
        free.dedup();
        if !self.keep(144 + 8 * (length + free.len())) {
            return Ty::UNKNOWN;
        }
        let ty = Ty(self.data.len() as u32);
        self.data.push(data.clone());
        self.free.push(match free.is_empty() {
            true => Rc::clone(&self.free[0]),
            false => free.into(),
        });
        self.numbers.insert(data, ty);
        ty
    }

    /// A type that consists of others.
    pub(crate) fn add_of(&mut self, data: Data, parts: &[Ty]) -> Ty {
        if let Some(ty) = self.numbers.get(&data) {
            return *ty;
        }
        let mut free = Vec::new();
        for part in parts {
            let own = self.free(*part);
            if !self.budget.spend(own.len()) {
                return Ty::UNKNOWN;
            }
            free.extend_from_slice(own);
        }
        self.add_open(data, &free)
    }

    pub(crate) fn env(&self, env: Env) -> &Rc<[(At, Ty)]> {
        &self.envs[env.0 as usize]
    }

    /// A list of types for type parameters. The first one for a parameter counts.
    pub(crate) fn add_env(&mut self, mut entries: Vec<(At, Ty)>) -> Env {
        if !self.budget.spend(entries.len() / 4 + 1) {
            return Env::EMPTY;
        }
        entries.sort_by_key(|(at, _)| *at);
        entries.dedup_by_key(|(at, _)| *at);
        let entries: Rc<[(At, Ty)]> = entries.into();
        if let Some(env) = self.env_numbers.get(&entries) {
            return *env;
        }
        if !self.keep(80 + 12 * entries.len()) {
            return Env::EMPTY;
        }
        let env = Env(self.envs.len() as u32);
        self.envs.push(Rc::clone(&entries));
        self.env_numbers.insert(entries, env);
        env
    }

    pub(crate) fn find(&self, env: Env, parameter: At) -> Option<Ty> {
        let entries = self.env(env);
        let found = entries.binary_search_by_key(&parameter, |(at, _)| *at);
        found.ok().map(|index| entries[index].1)
    }

    /// The parameters that are left when `env` replaces some of `own`.
    pub(crate) fn frees_of(&self, own: &[At], env: Env) -> Vec<At> {
        let mut free = Vec::new();
        for parameter in own {
            match self.find(env, *parameter) {
                Some(ty) => {
                    let inner = self.free(ty);
                    if self.budget.spend(inner.len()) {
                        free.extend_from_slice(inner);
                    }
                }
                None => free.push(*parameter),
            }
        }
        free
    }
}
