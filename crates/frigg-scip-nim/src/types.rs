//! Types, and what a declaration says when all names in it are resolved.

use std::sync::Arc;

use frigg_scip::{Budget, Key, Name, written};
use rustc_hash::FxHashSet;

use crate::facts::{Pointer, RoutineKind};

/// Types with more parts than this are not known. Generic types can double with every step.
pub(crate) const MAX_PARTS: usize = 200;

/// How many names of a template are kept. After a call of one that declares more, every name is open.
pub(crate) const MAX_INJECTS: usize = 1_000;

macro_rules! basics {
    ($($basic:ident = $name:literal,)+) => {
        written! {
            /// A type that the compiler knows.
            #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
            pub(crate) enum Basic { $($basic),+ }
        }

        impl Basic {
            /// `name` is normalized.
            pub(crate) fn from_name(name: &str) -> Option<Self> {
                match name { $($name => Some(Self::$basic),)+ _ => None }
            }
        }
    };
}

basics! {
    Int = "int", Int8 = "int8", Int16 = "int16", Int32 = "int32", Int64 = "int64",
    Uint = "uint", Uint8 = "uint8", Uint16 = "uint16", Uint32 = "uint32", Uint64 = "uint64",
    Float = "float", Float32 = "float32", Float64 = "float64",
    Bool = "bool", Char = "char", String = "string", Cstring = "cstring", Pointer = "pointer",
    Seq = "seq", Array = "array", OpenArray = "openarray", Unchecked = "uncheckedarray",
    Varargs = "varargs", Set = "set", Range = "range", Ordinal = "Ordinal", Iterable = "iterable",
    Untyped = "untyped", Typed = "typed", Auto = "auto", Void = "void",
    Typedesc = "typedesc", Type = "type", Static = "static", Sink = "sink", Lent = "lent",
    Owned = "owned",
    // Without parameters these stand for all types of the kind.
    Ref = "ref", Ptr = "ptr", Object = "object", Enum = "enum", Tuple = "tuple", Proc = "proc",
    Iterator = "iterator", Distinct = "distinct",
}

impl Basic {
    /// The size and sign of an integer type.
    pub(crate) fn integer(self) -> Option<(u8, bool)> {
        Some(match self {
            Self::Int | Self::Int64 => (64, true),
            Self::Int8 => (8, true),
            Self::Int16 => (16, true),
            Self::Int32 => (32, true),
            Self::Uint | Self::Uint64 => (64, false),
            Self::Uint8 => (8, false),
            Self::Uint16 => (16, false),
            Self::Uint32 => (32, false),
            _ => return None,
        })
    }

    /// Whether it stands for many types if it has no parameters.
    pub(crate) fn is_class(self) -> bool {
        self as u8 >= Self::Ref as u8
            || matches!(
                self,
                Self::Seq
                    | Self::Array
                    | Self::OpenArray
                    | Self::Unchecked
                    | Self::Set
                    | Self::Range
                    | Self::Ordinal
                    | Self::Iterable
                    | Self::Auto
                    | Self::Type
                    | Self::Static
            )
    }

    pub(crate) fn is_float(self) -> bool {
        matches!(self, Self::Float | Self::Float32 | Self::Float64)
    }
}

written! {
    /// A declaration: one of a module, or one that only the file knows.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub(crate) enum Id { Key(Key), Local(u32) }

    #[derive(Debug, Clone, PartialEq)]
    pub(crate) struct Part {
        pub name: Option<Name>,
        /// The declaration of the name.
        pub id: Option<Id>,
        pub ty: Ty,
    }

    #[derive(Debug, Clone, PartialEq)]
    pub(crate) struct Signature {
        pub parameters: Vec<Ty>,
        pub result: Ty,
        pub is_iterator: bool,
    }

    #[derive(Debug, Clone, PartialEq)]
    pub(crate) enum Ty {
        Unknown,
        /// Any type that has nothing to do with those that the project declares. It comes from a
        /// package that is not in the repository.
        Outside,
        Basic { kind: Basic, arguments: Arc<[Ty]> },
        /// Declared with a name, also if it is only another name for a type.
        Named { id: Id, arguments: Arc<[Ty]> },
        /// A type parameter of the declaration that this belongs to.
        Param(u32),
        Ref(Arc<Ty>),
        Ptr(Arc<Ty>),
        /// Something that can be assigned to, as in `var T`.
        Var(Arc<Ty>),
        Tuple(Arc<[Part]>),
        Routine(Arc<Signature>),
        Or(Arc<[Ty]>),
        /// Any other type than this.
        Not(Arc<Ty>),
        /// This type, or one that inherits from it. A macro that gets a whole routine can change
        /// what it returns.
        Below(Arc<Ty>),
        /// The type itself, as in `Foo.init()`.
        Typedesc(Arc<Ty>),
        /// Text, or something that is computed, between types.
        Value,
        /// A number that is written without a type. It is also the length of an array.
        Number(i64),
        FloatLiteral,
        Nil,
        /// A name that several enumerations have.
        Choice(Arc<[Ty]>),
        Void,
    }

    #[derive(Debug, Clone, PartialEq)]
    pub(crate) struct ParameterDecl {
        pub name: Name,
        pub id: Id,
        pub ty: Ty,
        pub has_default: bool,
        /// Whether the routine owns the value, so that it can change it.
        pub is_sink: bool,
    }

    #[derive(Debug, Clone, PartialEq)]
    pub(crate) struct RoutineDecl {
        pub kind: RoutineKind,
        pub constraints: Vec<Ty>,
        pub parameters: Vec<ParameterDecl>,
        pub result: Ty,
        pub injects: Vec<Name>,
        /// In the order of the positions.
        pub declares: Vec<(u32, bool)>,
        /// Those that could become names, for which nothing is known about the declaration.
        pub hides: Vec<u32>,
        /// Those whose code does not see all names of `declares`.
        pub blind: Vec<u32>,
        /// Whether a template declares more names than anyone keeps, so it could be any.
        pub is_vast: bool,
    }

    #[derive(Debug, Clone, PartialEq)]
    pub(crate) enum Nominal {
        Object { parent: Option<Ty>, pointer: Pointer },
        Enum,
        Distinct(Ty),
        Alias(Ty),
        Basic(Basic),
        Concept,
        Unknown,
    }

    #[derive(Debug, Clone, PartialEq)]
    pub(crate) enum Meaning {
        Value { ty: Ty, is_var: bool },
        Type(Nominal),
        EnumValue { ty: Ty, is_pure: bool },
        Routine(Box<RoutineDecl>),
        /// A type parameter inside of its declaration.
        Generic,
    }

    #[derive(Debug, Clone, PartialEq)]
    pub(crate) struct Decl {
        pub id: Id,
        pub name: Name,
        /// The path of the module that it belongs to.
        pub home: Name,
        pub is_exported: bool,
        pub is_library: bool,
        /// Whether it is there only if a `when` says so.
        pub is_maybe: bool,
        /// Whether it has type parameters.
        pub is_generic: bool,
        pub meaning: Meaning,
    }

    /// A field or a value of an enumeration.
    #[derive(Debug, Clone, PartialEq)]
    pub(crate) struct Member {
        pub id: Id,
        pub ty: Ty,
        pub home: Name,
        pub is_exported: bool,
        /// Whether a `when` decides about it.
        pub is_maybe: bool,
        pub is_library: bool,
    }
}

impl Ty {
    pub(crate) fn basic(kind: Basic) -> Self {
        Self::Basic {
            kind,
            arguments: Arc::default(),
        }
    }

    pub(crate) fn of(kind: Basic, arguments: Vec<Self>) -> Self {
        Self::Basic {
            kind,
            arguments: arguments.into(),
        }
    }

    /// The types between `[` and `]`.
    pub(crate) fn arguments(&self) -> &[Self] {
        match self {
            Self::Basic { arguments, .. } | Self::Named { arguments, .. } => arguments,
            _ => &[],
        }
    }

    /// Without `var` around it, for everything where a type that inherits from this one is as good.
    pub(crate) fn plain(&self) -> &Self {
        match self {
            Self::Var(inner) | Self::Below(inner) => inner.plain(),
            ty => ty,
        }
    }

    pub(crate) fn var(self) -> Self {
        match self {
            Self::Var(_) | Self::Unknown | Self::Outside => self,
            ty => Self::Var(ty.into()),
        }
    }

    /// The same type for something that nobody can change.
    pub(crate) fn no_var(self) -> Self {
        match self {
            Self::Var(inner) => inner.as_ref().clone(),
            ty => ty,
        }
    }

    pub(crate) fn is_unknown(&self) -> bool {
        matches!(self.plain(), Self::Unknown)
    }

    /// The type that a variable gets from a value.
    pub(crate) fn of_variable(&self) -> Self {
        let ty = match self {
            Self::Var(inner) => inner,
            ty => ty,
        };
        match ty {
            Self::Number(_) => Self::basic(Basic::Int),
            Self::FloatLiteral => Self::basic(Basic::Float),
            Self::Choice(_) | Self::Nil | Self::Value => Self::Unknown,
            ty => ty.clone(),
        }
    }

    /// Puts types in the place of the type parameters. Those that are not known become unknown.
    pub(crate) fn with(&self, arguments: &[Self], budget: &Budget) -> Self {
        let mut left = MAX_PARTS;
        let ty = self.replaced(arguments, &mut left);
        match budget.spend(MAX_PARTS - left) && left > 0 {
            true => ty,
            false => Self::Unknown,
        }
    }

    fn replaced(&self, arguments: &[Self], left: &mut usize) -> Self {
        // This also ends the recursion, because every level takes a part.
        let Some(rest) = left.checked_sub(1) else {
            return Self::Unknown;
        };
        // Too much for the limit, so there is no need to copy any of it.
        let width = match self {
            Self::Basic { arguments, .. } | Self::Named { arguments, .. } => arguments.len(),
            Self::Or(types) | Self::Choice(types) => types.len(),
            Self::Tuple(parts) => parts.len(),
            Self::Routine(signature) => signature.parameters.len(),
            _ => 0,
        };
        if width > rest {
            *left = 0;
            return Self::Unknown;
        }
        *left = rest;
        let mut one = |ty: &Arc<Self>| Arc::new(ty.replaced(arguments, left));
        match self {
            Self::Param(number) => match arguments.get(*number as usize) {
                Some(ty) => {
                    *left = left.saturating_sub(ty.parts(*left));
                    ty.clone()
                }
                None => Self::Unknown,
            },
            Self::Ref(ty) => Self::Ref(one(ty)),
            Self::Ptr(ty) => Self::Ptr(one(ty)),
            Self::Var(ty) => Self::Var(one(ty)),
            Self::Typedesc(ty) => Self::Typedesc(one(ty)),
            Self::Below(ty) => Self::Below(one(ty)),
            Self::Not(ty) => Self::Not(one(ty)),
            Self::Basic {
                kind,
                arguments: own,
            } if !own.is_empty() => Self::Basic {
                kind: *kind,
                arguments: replaced_all(own, arguments, left),
            },
            Self::Named { id, arguments: own } if !own.is_empty() => Self::Named {
                id: *id,
                arguments: replaced_all(own, arguments, left),
            },
            Self::Or(types) => Self::Or(replaced_all(types, arguments, left)),
            Self::Choice(types) => Self::Choice(replaced_all(types, arguments, left)),
            Self::Tuple(parts) => {
                let parts = parts.iter().map(|part| Part {
                    ty: part.ty.replaced(arguments, left),
                    ..part.clone()
                });
                Self::Tuple(parts.collect())
            }
            Self::Routine(signature) => Self::Routine(Arc::new(Signature {
                parameters: replaced_all(&signature.parameters, arguments, left).to_vec(),
                result: signature.result.replaced(arguments, left),
                is_iterator: signature.is_iterator,
            })),
            _ => self.clone(),
        }
    }

    /// Leaves out what only one file knows.
    pub(crate) fn without_locals(&self, budget: &Budget) -> Self {
        // Types that contain each other share their parts only as long as nothing is changed.
        match self.is_small() {
            true if self.any(&mut Self::is_local) => self.cleaned(budget),
            true => self.clone(),
            false => Self::Unknown,
        }
    }

    fn is_local(&self) -> bool {
        match self {
            Self::Named {
                id: Id::Local(_), ..
            } => true,
            Self::Tuple(parts) => parts
                .iter()
                .any(|part| matches!(part.id, Some(Id::Local(_)))),
            _ => false,
        }
    }

    fn cleaned(&self, budget: &Budget) -> Self {
        let clean = |ty: &Self| ty.cleaned(budget);
        let all = |types: &[Self]| types.iter().map(clean).collect::<Vec<_>>();
        let ty = budget.deeper(|| match self {
            Self::Named {
                id: Id::Local(_), ..
            } => Self::Unknown,
            Self::Named { id, arguments } if !arguments.is_empty() => Self::Named {
                id: *id,
                arguments: all(arguments).into(),
            },
            Self::Basic { kind, arguments } if !arguments.is_empty() => {
                Self::of(*kind, all(arguments))
            }
            Self::Ref(ty) => Self::Ref(clean(ty).into()),
            Self::Ptr(ty) => Self::Ptr(clean(ty).into()),
            Self::Var(ty) => Self::Var(clean(ty).into()),
            Self::Typedesc(ty) => Self::Typedesc(clean(ty).into()),
            Self::Below(ty) => Self::Below(clean(ty).into()),
            Self::Not(ty) => Self::Not(clean(ty).into()),
            Self::Or(types) => Self::Or(all(types).into()),
            Self::Tuple(parts) => {
                let is_local = self.is_local();
                let parts = parts.iter().map(|part| Part {
                    name: part.name,
                    id: part.id.filter(|_| !is_local),
                    ty: clean(&part.ty),
                });
                Self::Tuple(parts.collect())
            }
            Self::Routine(signature) => Self::Routine(Arc::new(Signature {
                parameters: all(&signature.parameters),
                result: clean(&signature.result),
                is_iterator: signature.is_iterator,
            })),
            ty => ty.clone(),
        });
        ty.unwrap_or(Self::Unknown)
    }

    /// Whether it has no more parts than types can have. Every value of a list of lists could
    /// make it larger.
    pub(crate) fn is_small(&self) -> bool {
        let is_leaf = match self {
            Self::Ref(_) | Self::Ptr(_) | Self::Var(_) | Self::Typedesc(_) | Self::Below(_) => {
                false
            }
            Self::Not(_) | Self::Tuple(_) | Self::Routine(_) => false,
            Self::Basic { arguments, .. }
            | Self::Named { arguments, .. }
            | Self::Or(arguments)
            | Self::Choice(arguments) => arguments.is_empty(),
            _ => true,
        };
        is_leaf || self.parts(MAX_PARTS) < MAX_PARTS
    }

    /// How many parts are compared at most.
    pub(crate) fn size(&self) -> usize {
        self.parts(MAX_PARTS)
    }

    /// How many parts it has, or `limit` if there are more.
    fn parts(&self, limit: usize) -> usize {
        let mut count = 0;
        let is_more = self.any(&mut |_| {
            count += 1;
            count >= limit
        });
        if is_more { limit } else { count }
    }

    /// Whether something is true for one of its parts.
    fn any(&self, is_wanted: &mut dyn FnMut(&Self) -> bool) -> bool {
        let limit = MAX_PARTS;
        let mut waiting = vec![self];
        while let Some(ty) = waiting.pop() {
            if is_wanted(ty) {
                return true;
            }
            match ty {
                Self::Ref(ty)
                | Self::Ptr(ty)
                | Self::Var(ty)
                | Self::Typedesc(ty)
                | Self::Not(ty)
                | Self::Below(ty) => {
                    waiting.push(ty);
                }
                Self::Basic { arguments, .. }
                | Self::Named { arguments, .. }
                | Self::Or(arguments)
                | Self::Choice(arguments) => waiting.extend(arguments.iter().take(limit)),
                Self::Tuple(parts) => waiting.extend(parts.iter().take(limit).map(|part| &part.ty)),
                Self::Routine(signature) => {
                    waiting.extend(signature.parameters.iter().take(limit));
                    waiting.push(&signature.result);
                }
                _ => {}
            }
        }
        false
    }
}

fn replaced_all(types: &[Ty], arguments: &[Ty], left: &mut usize) -> Arc<[Ty]> {
    if *left < types.len() {
        *left = 0;
        return Arc::default();
    }
    types
        .iter()
        .map(|ty| ty.replaced(arguments, left))
        .collect()
}

impl Meaning {
    /// What is certain if either of the two is meant. Alternatives of a `when` can declare the
    /// same name.
    pub(crate) fn join(&mut self, other: &Self, budget: &Budget) {
        if !budget.spend(self.size() + other.size()) {
            return;
        }
        match (self, other) {
            (
                Self::Value { ty, is_var },
                Self::Value {
                    ty: other,
                    is_var: other_var,
                },
            ) => {
                if ty != other {
                    *ty = Ty::Unknown;
                }
                *is_var |= other_var;
            }
            (Self::Routine(routine), Self::Routine(other)) => {
                if routine.result != other.result {
                    routine.result = Ty::Unknown;
                }
                for (known, other) in routine.constraints.iter_mut().zip(&other.constraints) {
                    if known != other {
                        *known = Ty::Unknown;
                    }
                }
                for (parameter, other) in routine.parameters.iter_mut().zip(&other.parameters) {
                    if parameter.ty != other.ty {
                        parameter.ty = Ty::Unknown;
                    }
                    // Only the first declaration of a routine has the values.
                    parameter.has_default |= other.has_default;
                    parameter.is_sink &= other.is_sink;
                }
                routine.is_vast |= other.is_vast;
                routine.inject(&other.injects);
                // What only one of them declares could be there.
                let [one, two] = [&routine.declares, &other.declares]
                    .map(|all| all.iter().copied().collect::<FxHashSet<_>>());
                let uneven = one.symmetric_difference(&two);
                routine.hides.extend(uneven.map(|(position, _)| *position));
                routine.hides.extend(&other.hides);
                routine.hides.sort_unstable();
                routine.hides.dedup();
                routine.declares.retain(|position| two.contains(position));
                routine.blind.extend(&other.blind);
                routine.blind.sort_unstable();
                routine.blind.dedup();
            }
            (Self::Type(nominal), Self::Type(other)) if nominal != other => {
                *nominal = Nominal::Unknown;
            }
            _ => {}
        }
    }

    /// About how much a copy takes.
    pub(crate) fn size(&self) -> usize {
        match self {
            Self::Routine(routine) => {
                1 + routine.parameters.len()
                    + routine.constraints.len()
                    + routine.injects.len()
                    + routine.declares.len()
                    + routine.hides.len()
                    + routine.blind.len()
            }
            _ => 1,
        }
    }
}

impl RoutineDecl {
    pub(crate) fn is_meta(&self) -> bool {
        matches!(self.kind, RoutineKind::Template | RoutineKind::Macro)
    }

    pub(crate) fn declares_any(&self) -> bool {
        self.is_vast || self.declares_arguments() || !self.injects.is_empty()
    }

    /// Whether arguments can become names.
    pub(crate) fn declares_arguments(&self) -> bool {
        !(self.declares.is_empty() && self.hides.is_empty())
    }

    /// Whether the argument for a parameter becomes a name for sure, and then whether only the code
    /// that the template gets sees it.
    pub(crate) fn declares(&self, place: u32) -> Option<bool> {
        let declares = &self.declares;
        let found = declares.binary_search_by_key(&place, |(position, _)| *position);
        found.ok().map(|number| declares[number].1)
    }

    /// Adds names that a template declares.
    fn inject(&mut self, names: &[Name]) {
        self.injects.extend(names);
        self.injects.sort_unstable();
        self.injects.dedup();
        self.is_vast |= self.injects.len() > MAX_INJECTS;
        if self.is_vast {
            self.injects = Vec::new();
        }
    }

    /// Adds what another template declares that this one uses. Returns whether that is new.
    ///
    /// There are many ways to give a name to a template, so if the other one makes names of its
    /// arguments then any name in the code of this one could be declared.
    pub(crate) fn declare_through(
        &mut self,
        uses: &[(Name, bool)],
        other: &Self,
        budget: &Budget,
    ) -> bool {
        let given = match other.declares_arguments() {
            true => uses,
            false => &[],
        };
        // What is new is kept, and every template that uses this one can get it too.
        let work = self.injects.len() + other.injects.len() + given.len() + self.parameters.len();
        if self.is_vast || !budget.spend(16 * (1 + work)) {
            return false;
        }
        let before = (self.injects.len(), self.hides.len());
        self.is_vast |= other.is_vast;
        let given = given.iter().filter(|(_, is_given)| *is_given);
        let given = given.map(|(name, _)| *name).collect::<FxHashSet<_>>();
        let known = self.declares.iter().map(|(position, _)| position);
        let known = known.chain(&self.hides).copied();
        let known = known.collect::<FxHashSet<u32>>();
        let own = (0..).zip(&self.parameters);
        let own = own.filter(|(position, parameter)| {
            given.contains(&parameter.name) && !known.contains(position)
        });
        self.hides.extend(own.map(|(position, _)| position));
        let parameters = self.parameters.iter().map(|parameter| parameter.name);
        let parameters = parameters.collect::<FxHashSet<_>>();
        let mut names = other.injects.clone();
        names.extend(given.into_iter().filter(|name| !parameters.contains(name)));
        self.inject(&names);
        self.is_vast || before != (self.injects.len(), self.hides.len())
    }
}

impl Decl {
    pub(crate) fn routine(&self) -> Option<&RoutineDecl> {
        match &self.meaning {
            Meaning::Routine(routine) => Some(routine),
            _ => None,
        }
    }

    /// Whether several things can have its name.
    pub(crate) fn is_overloadable(&self) -> bool {
        matches!(
            self.meaning,
            Meaning::Routine(_) | Meaning::EnumValue { .. }
        )
    }
}
