//! Types as numbers: two types are identical if they have the same number, except for struct and
//! interface types that are written twice.

use frigg_scip::Key;
use rustc_hash::FxHashMap;

use crate::ast::Direction;
use crate::names::{Name, Word};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct Ty(u32);

/// A list of types.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Tys(u32);

/// A declaration with type parameters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Owner(pub u32);

macro_rules! basic_types {
    ($($constant:ident,)+) => {
        #[allow(non_camel_case_types, clippy::upper_case_acronyms)]
        enum Known { $($constant,)+ COUNT }

        impl Ty {
            $(pub(crate) const $constant: Self = Self(Known::$constant as u32);)+
        }
    };
}

basic_types! {
    // Could be anything.
    UNKNOWN,
    // Something from outside of the repository, in which no type of the repository can be.
    OUTSIDE,
    ANY,
    ERROR,
    COMPARABLE,
    NIL,
    UNTYPED_BOOL,
    UNTYPED_INT,
    UNTYPED_RUNE,
    UNTYPED_FLOAT,
    UNTYPED_COMPLEX,
    UNTYPED_STRING,
    BOOL,
    STRING,
    INT,
    INT8,
    INT16,
    INT32,
    INT64,
    UINT,
    UINT8,
    UINT16,
    UINT32,
    UINT64,
    UINTPTR,
    FLOAT32,
    FLOAT64,
    COMPLEX64,
    COMPLEX128,
}

impl Ty {
    /// The type that Go declares by itself under a name.
    pub(crate) fn predeclared(name: Name) -> Option<Self> {
        Some(match name.word() {
            Word::Any => Self::ANY,
            Word::Bool => Self::BOOL,
            Word::Byte | Word::Uint8 => Self::UINT8,
            Word::Comparable => Self::COMPARABLE,
            Word::Complex64 => Self::COMPLEX64,
            Word::Complex128 => Self::COMPLEX128,
            Word::ErrorType => Self::ERROR,
            Word::Float32 => Self::FLOAT32,
            Word::Float64 => Self::FLOAT64,
            Word::Int => Self::INT,
            Word::Int8 => Self::INT8,
            Word::Int16 => Self::INT16,
            Word::Int32 | Word::Rune => Self::INT32,
            Word::Int64 => Self::INT64,
            Word::String => Self::STRING,
            Word::Uint => Self::UINT,
            Word::Uint16 => Self::UINT16,
            Word::Uint32 => Self::UINT32,
            Word::Uint64 => Self::UINT64,
            Word::Uintptr => Self::UINTPTR,
            _ => return None,
        })
    }

    pub(crate) fn is_untyped(self) -> bool {
        (Self::NIL..=Self::UNTYPED_STRING).contains(&self)
    }

    pub(crate) fn is_integer(self) -> bool {
        (Self::INT..=Self::UINTPTR).contains(&self) || self == Self::UNTYPED_INT
    }

    /// The type of a variable with this value.
    pub(crate) fn of_variable(self) -> Self {
        match self {
            Self::UNTYPED_BOOL => Self::BOOL,
            Self::UNTYPED_INT => Self::INT,
            Self::UNTYPED_RUNE => Self::INT32,
            Self::UNTYPED_FLOAT => Self::FLOAT64,
            Self::UNTYPED_COMPLEX => Self::COMPLEX128,
            Self::UNTYPED_STRING => Self::STRING,
            Self::NIL => Self::UNKNOWN,
            _ => self,
        }
    }

    /// Whether nothing is known about what is in it.
    pub(crate) fn is_vague(self) -> bool {
        self == Self::UNKNOWN || self == Self::OUTSIDE
    }
}

impl Tys {
    pub(crate) const NONE: Self = Self(0);
}

/// How a type is made from others.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Form {
    /// One of the constants of [`Ty`].
    Basic(u32),
    /// A type of a package that nobody can look at, by its package and name.
    Foreign(frigg_scip::Name, Name, Tys),
    Named(Key, Tys),
    /// A type that is declared in a function.
    Local(u32, Tys),
    Param(Owner, u32),
    Pointer(Ty),
    Slice(Ty),
    /// `u64::MAX` for a length that is not known.
    Array(Ty, u64),
    Map(Ty, Ty),
    Chan(Direction, Ty),
    Function {
        params: Tys,
        results: Tys,
        /// The last parameter is then a slice.
        is_variadic: bool,
    },
    /// What a call with several results, or with none, returns.
    Tuple(Tys),
    /// A literal, with types for the type parameters that are visible in it.
    Struct(u32, Tys),
    Interface(u32, Tys),
}

#[derive(Debug, Clone, Copy)]
struct Info {
    form: Form,
    /// How many types it is made of.
    size: u32,
    has_params: bool,
    /// Whether it is a type of the repository, without its parts.
    is_own: bool,
    /// Whether a type of the repository can be in it.
    has_own: bool,
    /// Whether the same number always means the same type.
    is_certain: bool,
}

/// Types with more parts are given up, so nothing takes longer for one type than this.
const MAX_SIZE: u32 = 500;

#[derive(Debug)]
pub(crate) struct Types {
    infos: Vec<Info>,
    numbers: FxHashMap<Form, Ty>,
    lists: Vec<Box<[Ty]>>,
    list_numbers: FxHashMap<Box<[Ty]>, Tys>,
}

impl Types {
    pub(crate) fn new() -> Self {
        let infos = (0..Known::COUNT as u32).map(|number| Info {
            form: Form::Basic(number),
            size: 1,
            has_params: false,
            is_own: number == Ty::UNKNOWN.0,
            has_own: number == Ty::UNKNOWN.0,
            is_certain: number != Ty::UNKNOWN.0 && number != Ty::OUTSIDE.0,
        });
        Self {
            infos: infos.collect(),
            numbers: FxHashMap::default(),
            lists: vec![Box::default()],
            list_numbers: FxHashMap::from_iter([(Box::default(), Tys::NONE)]),
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.infos.len() + self.lists.len()
    }

    pub(crate) fn form(&self, ty: Ty) -> Form {
        self.infos[ty.0 as usize].form
    }

    pub(crate) fn has_params(&self, ty: Ty) -> bool {
        self.infos[ty.0 as usize].has_params
    }

    /// Whether a named type belongs to the repository, whatever its arguments are.
    pub(crate) fn is_own(&self, ty: Ty) -> bool {
        self.infos[ty.0 as usize].is_own
    }

    pub(crate) fn has_own(&self, ty: Ty) -> bool {
        self.infos[ty.0 as usize].has_own
    }

    /// How many types it is made of.
    pub(crate) fn size(&self, ty: Ty) -> usize {
        self.infos[ty.0 as usize].size as usize
    }

    /// Whether two types with this number are identical for certain. They are not if something in
    /// them is not known.
    pub(crate) fn is_certain(&self, ty: Ty) -> bool {
        self.infos[ty.0 as usize].is_certain
    }

    pub(crate) fn list(&self, list: Tys) -> &[Ty] {
        &self.lists[list.0 as usize]
    }

    pub(crate) fn add_list(&mut self, types: &[Ty]) -> Tys {
        if let Some(list) = self.list_numbers.get(types) {
            return *list;
        }
        let list = Tys(self.lists.len() as u32);
        self.lists.push(types.into());
        self.list_numbers.insert(types.into(), list);
        list
    }

    /// The type with a form. `is_own` tells whether a named type belongs to the repository.
    pub(crate) fn add(&mut self, form: Form, is_own: bool) -> Ty {
        if let Some(ty) = self.numbers.get(&form) {
            return *ty;
        }
        let mut info = Info {
            form,
            size: 1,
            has_params: matches!(form, Form::Param(..)),
            is_own,
            has_own: is_own,
            is_certain: !matches!(form, Form::Array(_, u64::MAX)),
        };
        let mut part = |part: Ty| {
            let part = self.infos[part.0 as usize];
            info.size = info.size.saturating_add(part.size);
            info.has_params |= part.has_params;
            info.has_own |= part.has_own;
            info.is_certain &= part.is_certain;
        };
        match form {
            Form::Basic(_) | Form::Param(..) => {}
            Form::Pointer(inner)
            | Form::Slice(inner)
            | Form::Array(inner, _)
            | Form::Chan(_, inner) => part(inner),
            Form::Map(key, value) => {
                part(key);
                part(value);
            }
            Form::Function {
                params, results, ..
            } => {
                let lists = [params, results];
                let lists = lists.iter().flat_map(|list| &self.lists[list.0 as usize]);
                lists.for_each(|ty| part(*ty));
            }
            Form::Foreign(_, _, list)
            | Form::Named(_, list)
            | Form::Local(_, list)
            | Form::Tuple(list)
            | Form::Struct(_, list)
            | Form::Interface(_, list) => {
                self.lists[list.0 as usize].iter().for_each(|ty| part(*ty));
            }
        }
        if info.size > MAX_SIZE {
            return Ty::UNKNOWN;
        }
        let ty = Ty(self.infos.len() as u32);
        self.infos.push(info);
        self.numbers.insert(form, ty);
        ty
    }

    /// Replaces type parameters. `from` are the parameters, and `to` has a type for each.
    pub(crate) fn replace(&mut self, ty: Ty, from: Tys, to: Tys) -> Ty {
        if from == to || !self.has_params(ty) {
            return ty;
        }
        let own = self.infos[ty.0 as usize];
        let list = |types: &mut Self, list: Tys| types.replace_all(list, from, to);
        let form = match own.form {
            Form::Basic(_) => return ty,
            Form::Param(..) => {
                let position = self.list(from).iter().position(|param| *param == ty);
                let new = position.and_then(|position| self.list(to).get(position));
                return new.copied().unwrap_or(ty);
            }
            Form::Foreign(package, name, args) => Form::Foreign(package, name, list(self, args)),
            Form::Named(def, args) => Form::Named(def, list(self, args)),
            Form::Local(number, args) => Form::Local(number, list(self, args)),
            Form::Pointer(inner) => Form::Pointer(self.replace(inner, from, to)),
            Form::Slice(inner) => Form::Slice(self.replace(inner, from, to)),
            Form::Array(inner, length) => Form::Array(self.replace(inner, from, to), length),
            Form::Map(key, value) => {
                Form::Map(self.replace(key, from, to), self.replace(value, from, to))
            }
            Form::Chan(direction, inner) => Form::Chan(direction, self.replace(inner, from, to)),
            Form::Function {
                params,
                results,
                is_variadic,
            } => Form::Function {
                params: list(self, params),
                results: list(self, results),
                is_variadic,
            },
            Form::Tuple(parts) => Form::Tuple(list(self, parts)),
            Form::Struct(number, args) => Form::Struct(number, list(self, args)),
            Form::Interface(number, args) => Form::Interface(number, list(self, args)),
        };
        self.add(form, own.is_own)
    }

    pub(crate) fn replace_all(&mut self, list: Tys, from: Tys, to: Tys) -> Tys {
        let count = self.list(list).len();
        let new = (0..count).map(|at| {
            let ty = self.list(list)[at];
            self.replace(ty, from, to)
        });
        let new = new.collect::<Vec<_>>();
        self.add_list(&new)
    }
}
