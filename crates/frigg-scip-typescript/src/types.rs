//! Per-file type interning and generic substitutions for the TypeScript checker.

use std::cell::Cell;
use std::rc::Rc;

use frigg_scip::{Budget, Name};
use rustc_hash::FxHashMap;

use crate::checker::{At, Sym};
use crate::project::Space;

/// Type identity local to one [`Types`] table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct Ty(u32);

/// Interned type parameter substitutions in [`Types`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Env(u32);

impl Env {
    pub(crate) const EMPTY: Self = Self(0);
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum Data {
    /// Unresolved by the checker; distinct from the TypeScript type `unknown`.
    Unknown,
    /// External type known not to contain project declarations.
    Outside,
    Any,
    /// TypeScript's explicit `unknown` top type.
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
    Object,
    True,
    False,
    Text(Name),
    Digits(Name),
    /// `unique symbol` identified by its declaration.
    Unique(At),
    /// An instance of a class or an interface, with its type arguments.
    Named(Sym, Rc<[Ty]>),
    /// Unexpanded type alias with its arguments.
    Alias(Sym, Rc<[Ty]>),
    /// Any member of an enum.
    Enum(Sym),
    EnumMember(At),
    /// Value side of a class, enum or namespace.
    Value(Sym),
    Module(Space),
    /// Object type or object literal under a substitution environment.
    Members(At, Env),
    /// A function with all of its overloads.
    Function(Rc<[At]>, Env),
    /// Type parameter, or polymorphic `this` for a class or interface declaration.
    Parameter(At),
    /// The flag marks a variadic tuple element.
    Tuple(Rc<[(Ty, bool)]>),
    Union(Rc<[Ty]>),
    /// Unresolved alternatives, not a union. Only shared facts are certain.
    Choice(Rc<[Ty]>),
    Intersection(Rc<[Ty]>),
    /// Deferred dependent or mapped type with its substitution environment.
    Node(At, Env),
}

impl Data {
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

/// Cap estimated retained storage at 96 MiB per file, independently of the work budget.
const MAX_KEPT: usize = 96 << 20;

/// Interned types and substitution environments retained until file resolution ends.
#[derive(Debug)]
pub(crate) struct Types<'b> {
    budget: &'b Budget,
    /// Estimated bytes retained for the current file.
    kept: Cell<usize>,
    data: Vec<Data>,
    /// Free parameters indexed by type ID.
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

    /// Charge retained storage against the work budget. Exceeding `MAX_KEPT` exhausts it.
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

    /// Sorted, deduplicated parameters available for substitution.
    pub(crate) fn free(&self, ty: Ty) -> &Rc<[At]> {
        &self.free[ty.0 as usize]
    }

    pub(crate) fn is_open(&self, ty: Ty) -> bool {
        !self.free(ty).is_empty()
    }

    /// Intern a closed type without free parameters.
    pub(crate) fn add(&mut self, data: Data) -> Ty {
        self.add_open(data, &[])
    }

    /// Intern an open type. Free parameters may arrive unsorted or repeated,
    /// but their set must depend only on `data`: cache hits reuse the first set.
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

    /// Intern a composite type with the free parameters of its parts.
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

    /// Intern substitutions, keeping the first binding for each parameter.
    pub(crate) fn add_env(&mut self, mut entries: Vec<(At, Ty)>) -> Env {
        if !self.budget.spend(entries.len() / 4 + 1) {
            return Env::EMPTY;
        }
        entries.sort_by_key(|(at, _)| *at);
        entries.dedup_by_key(|(at, _)| *at);
        if let Some(env) = self.env_numbers.get(entries.as_slice()) {
            return *env;
        }
        if !self.keep(80 + 12 * entries.len()) {
            return Env::EMPTY;
        }
        let entries: Rc<[(At, Ty)]> = entries.into();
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

    /// Free parameters remaining after applying `env` to `own`.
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
