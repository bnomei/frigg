//! What a file declares, as it is written.

use frigg_scip::{Budget, In, Name, Out, Stored, Written, stored};
use rustc_hash::FxHashMap;

use crate::syntax::normalized;

/// Where a name is. This is known only while the file is resolved: facts are the same wherever
/// things are, so it is neither stored nor compared.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct At {
    pub start: u32,
    pub end: u32,
}

impl PartialEq for At {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Written for At {
    fn write(&self, _: &mut Out) {}
}

impl Stored for At {
    fn read(_: &mut In<'_>) -> Option<Self> {
        Some(Self::default())
    }
}

stored! {
    /// A name where it is declared.
    #[derive(Debug, Clone, PartialEq)]
    pub(crate) struct Ident {
        pub text: Box<str>,
        pub at: At,
    }

    /// A type as the code writes it.
    #[derive(Debug, Clone, PartialEq)]
    pub(crate) enum TypeCode {
        Unknown,
        Name(Name),
        /// `module.name`
        Qualified { module: Name, name: Name },
        /// `base[arguments]`
        Apply { base: Box<TypeCode>, arguments: Vec<TypeCode> },
        /// Something between types that is not one, as in `Matrix[N + 1, int]`.
        Value,
        /// `array[3, int]`
        Number(i64),
        Ref(Box<TypeCode>),
        Ptr(Box<TypeCode>),
        Var(Box<TypeCode>),
        /// `not void`
        Not(Box<TypeCode>),
        Tuple(Vec<TupleField>),
        Routine {
            parameters: Vec<TypeCode>,
            result: Option<Box<TypeCode>>,
            /// Like those of a routine.
            macros: Vec<Name>,
            is_iterator: bool,
        },
        Or(Vec<TypeCode>),
    }

    #[derive(Debug, Clone, PartialEq)]
    pub(crate) struct TupleField {
        pub name: Option<Ident>,
        pub ty: TypeCode,
    }

    #[derive(Debug, Clone, PartialEq)]
    pub(crate) struct Parameter {
        pub name: Ident,
        /// `None` if only a default value says what it is.
        pub ty: Option<TypeCode>,
        /// The type of the default value, if a literal shows it.
        pub default: Option<TypeCode>,
        /// The default value, if it is short and nothing else says the type.
        pub code: Option<Box<str>>,
    }

    #[derive(Debug, Clone, PartialEq)]
    pub(crate) struct Generic {
        pub name: Ident,
        pub constraint: Option<TypeCode>,
    }

    #[derive(Debug, Clone, PartialEq)]
    pub(crate) struct Field {
        pub name: Ident,
        pub is_exported: bool,
        /// Whether a `when` decides about it.
        pub is_maybe: bool,
        pub ty: TypeCode,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum Pointer { None, Ref, Ptr }

    #[derive(Debug, Clone, PartialEq)]
    pub(crate) enum Body {
        Object { parent: Option<TypeCode>, fields: Vec<Field>, pointer: Pointer },
        Enum { values: Vec<Ident>, is_pure: bool },
        Distinct(TypeCode),
        Alias(TypeCode),
        /// Something that the compiler knows, such as `int`.
        Magic,
        Concept,
        Unknown,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum RoutineKind { Proc, Func, Method, Converter, Iterator, Template, Macro }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum Keyword { Let, Var, Const }

    #[derive(Debug, Clone, PartialEq)]
    pub(crate) struct Routine {
        pub kind: RoutineKind,
        pub parameters: Vec<Parameter>,
        pub result: Option<TypeCode>,
        /// Pragmas that can be macros, which get the whole routine and can change it.
        pub macros: Vec<Name>,
        pub has_body: bool,
        /// What a template declares in the code around its call.
        pub injects: Vec<Name>,
        /// The parameters of a template whose arguments become names, by position, and whether
        /// only the code that it gets sees them.
        pub declares: Vec<(u32, bool)>,
        /// Those whose arguments could become names.
        pub hides: Vec<u32>,
        /// Those whose arguments do not see all names of `declares`, at least at one of the places
        /// where the template uses them.
        pub blind: Vec<u32>,
        /// Whether a template declares more names than anyone keeps.
        pub is_vast: bool,
        /// All other names in the code of a template, which can be templates that declare
        /// something, and whether the code could hand the name on to one.
        pub uses: Vec<(Name, bool)>,
        /// The whole code, if it is short and the type of the result has to be read from it.
        pub code: Option<Box<str>>,
    }

    #[derive(Debug, Clone, PartialEq)]
    pub(crate) enum What {
        Variable {
            keyword: Keyword,
            ty: Option<TypeCode>,
            /// The value, if it is short and nothing else says the type.
            code: Option<Box<str>>,
            /// Which part of a tuple it gets, from the outside to the inside.
            path: Vec<u32>,
        },
        Type(Body),
        Routine(Box<Routine>),
    }

    /// One alternative of a `when`, and the number of the `when` in the file.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub(crate) struct Branch {
        pub when: u32,
        pub alternative: u32,
        /// How many alternatives there are, or 0 if there is no `else`.
        pub count: u32,
    }

    #[derive(Debug, Clone, PartialEq)]
    pub(crate) struct Item {
        pub name: Ident,
        pub is_exported: bool,
        pub branches: Vec<Branch>,
        pub generics: Vec<Generic>,
        pub what: What,
    }

    /// Which names of a module something is about.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub(crate) enum Choice {
        All,
        Only(Vec<Name>),
        Except(Vec<Name>),
    }

    #[derive(Debug, Clone, PartialEq)]
    pub(crate) struct Import {
        /// As in `std/strutils` or `../foo`.
        pub path: Box<str>,
        /// What the file calls it.
        pub name: Name,
        pub choice: Choice,
        /// `{.all.}` also shows what is not exported.
        pub with_private: bool,
        /// Whether a `when` decides about it.
        pub is_maybe: bool,
    }

    #[derive(Debug, Clone, PartialEq)]
    pub(crate) struct Include {
        pub path: Box<str>,
        pub branches: Vec<Branch>,
    }

    #[derive(Debug, Clone, PartialEq)]
    pub(crate) struct Export {
        /// The module in `export module.name`.
        pub module: Option<Name>,
        pub name: Name,
        pub except: Vec<Name>,
        /// Whether a `when` decides about it.
        pub is_maybe: bool,
    }

    #[derive(Debug, Clone, PartialEq, Default)]
    pub struct Facts {
        pub(crate) imports: Vec<Import>,
        pub(crate) includes: Vec<Include>,
        pub(crate) exports: Vec<Export>,
        pub(crate) items: Vec<Item>,
        /// Where a configuration says that modules are, relative to its directory.
        pub(crate) paths: Vec<Box<str>>,
        /// What only a part of the code sees, and whether that is a routine.
        pub(crate) locals: Vec<(Name, bool)>,
    }
}

impl Ident {
    pub(crate) fn name(&self) -> Name {
        name_of(&self.text)
    }
}

pub(crate) fn name_of(written: &str) -> Name {
    Name::of(&normalized(written))
}

impl Routine {
    /// How many parts the types of the parameters have.
    pub(crate) fn size(&self) -> usize {
        let sizes = self
            .parameters
            .iter()
            .filter_map(Parameter::says)
            .map(TypeCode::size);
        self.parameters.len() + sizes.sum::<usize>()
    }
}

impl Parameter {
    /// The type, as far as the code says it.
    pub(crate) fn says(&self) -> Option<&TypeCode> {
        self.ty.as_ref().or(self.default.as_ref())
    }
}

/// What a declared name is, with the item that it belongs to.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Declared<'f> {
    Item(&'f Item),
    Generic,
    Parameter,
    Field,
    EnumValue,
    TupleField(&'f [TupleField]),
}

impl TypeCode {
    /// What is wanted of the type in `typedesc[wanted]`, or nothing for `typedesc` alone.
    pub(crate) fn typedesc(&self) -> Option<Option<&Self>> {
        let is_typedesc = |ty: &Self| *ty == Self::Name(name_of("typedesc"));
        match self {
            Self::Apply { base, arguments } if is_typedesc(base) => match arguments.as_slice() {
                [wanted] => Some(Some(wanted)),
                _ => None,
            },
            ty => is_typedesc(ty).then_some(None),
        }
    }

    /// How many parts it has.
    pub(crate) fn size(&self) -> usize {
        let all = |types: &[Self]| types.iter().map(Self::size).sum::<usize>();
        1 + match self {
            Self::Unknown | Self::Name(_) | Self::Qualified { .. } => 0,
            Self::Value | Self::Number(_) => 0,
            Self::Apply { base, arguments } => base.size() + all(arguments),
            Self::Ref(ty) | Self::Ptr(ty) | Self::Var(ty) | Self::Not(ty) => ty.size(),
            Self::Tuple(fields) => fields.iter().map(|field| field.ty.size()).sum(),
            Self::Routine {
                parameters, result, ..
            } => all(parameters) + result.as_ref().map_or(0, |result| result.size()),
            Self::Or(types) => all(types),
        }
    }

    /// The named fields of all tuples in it.
    pub(crate) fn tuple_fields<'f>(&'f self, found: &mut dyn FnMut(&'f [TupleField], &'f Ident)) {
        // Reading the state and lowering the code both limit how deep types are.
        match self {
            Self::Unknown
            | Self::Name(_)
            | Self::Qualified { .. }
            | Self::Value
            | Self::Number(_) => {}
            Self::Apply { base, arguments } => {
                base.tuple_fields(found);
                arguments.iter().for_each(|ty| ty.tuple_fields(found));
            }
            Self::Ref(ty) | Self::Ptr(ty) | Self::Var(ty) | Self::Not(ty) => ty.tuple_fields(found),
            Self::Tuple(fields) => {
                for field in fields {
                    if let Some(name) = &field.name {
                        found(fields, name);
                    }
                    field.ty.tuple_fields(found);
                }
            }
            Self::Routine {
                parameters, result, ..
            } => {
                parameters.iter().for_each(|ty| ty.tuple_fields(found));
                result.iter().for_each(|ty| ty.tuple_fields(found));
            }
            Self::Or(types) => types.iter().for_each(|ty| ty.tuple_fields(found)),
        }
    }
}

impl Item {
    /// Everything that it declares, itself first. The order says which symbol a name gets, so it
    /// is the same for the facts of the project and those of the file that is resolved.
    pub(crate) fn names<'f>(&'f self, found: &mut impl FnMut(Declared<'f>, &'f Ident)) {
        found(Declared::Item(self), &self.name);
        for generic in &self.generics {
            found(Declared::Generic, &generic.name);
        }
        let in_type = |ty: &'f TypeCode, found: &mut dyn FnMut(Declared<'f>, &'f Ident)| {
            ty.tuple_fields(&mut |tuple, name| found(Declared::TupleField(tuple), name));
        };
        match &self.what {
            What::Variable { ty, .. } => ty.iter().for_each(|ty| in_type(ty, found)),
            What::Routine(routine) => {
                for parameter in &routine.parameters {
                    found(Declared::Parameter, &parameter.name);
                    parameter.ty.iter().for_each(|ty| in_type(ty, found));
                }
                routine.result.iter().for_each(|ty| in_type(ty, found));
            }
            What::Type(Body::Object { fields, .. }) => {
                for field in fields {
                    found(Declared::Field, &field.name);
                    in_type(&field.ty, found);
                }
            }
            What::Type(Body::Enum { values, .. }) => {
                for value in values {
                    found(Declared::EnumValue, value);
                }
            }
            What::Type(Body::Distinct(ty) | Body::Alias(ty)) => in_type(ty, found),
            What::Type(Body::Magic | Body::Concept | Body::Unknown) => {}
        }
    }

    /// Whether both can never be there together, because a `when` chooses between them.
    pub(crate) fn excludes(&self, other: &Self) -> bool {
        excludes(&self.branches, &other.branches)
    }
}

/// Whether one of these is there whatever the conditions are, because every `when` on the way has an
/// `else`, and all of its alternatives lead to one.
pub(crate) fn is_certain(all: &[&[Branch]], budget: &Budget) -> bool {
    if !budget.spend(8 * all.len()) {
        return false;
    }
    let mut inside: FxHashMap<Branch, Vec<&[Branch]>> = FxHashMap::default();
    for branches in all {
        match branches.split_first() {
            None => return true,
            Some((first, inner)) => inside.entry(*first).or_default().push(inner),
        }
    }
    let mut certain: FxHashMap<u32, u32> = FxHashMap::default();
    inside.iter().any(|(branch, inner)| {
        let inner = || is_certain(inner, budget);
        if branch.count == 0 || budget.deeper(inner) != Some(true) {
            return false;
        }
        let count = certain.entry(branch.when).or_default();
        *count += 1;
        *count == branch.count
    })
}

/// Whether these are in different alternatives of the same `when`. They are from the outside to
/// the inside, so only the first difference counts.
pub(crate) fn excludes(one: &[Branch], other: &[Branch]) -> bool {
    let mut both = one.iter().zip(other);
    let different = both.find(|(one, other)| one != other);
    different.is_some_and(|(one, other)| one.when == other.when)
}
