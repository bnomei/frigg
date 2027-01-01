//! Position-independent Nim declarations, imports and search paths for incremental indexing.
//! Names and type syntax remain unresolved until project construction.

use frigg_scip::{Budget, In, Name, Out, Stored, Written, stored};
use rustc_hash::FxHashMap;

use crate::syntax::normalized;

/// Transient byte span. Moving a declaration alone must not affect stored facts or equality.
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
    #[derive(Debug, Clone, PartialEq)]
    pub(crate) struct Ident {
        pub text: Box<str>,
        pub at: At,
    }

    /// Unresolved type syntax.
    #[derive(Debug, Clone, PartialEq)]
    pub(crate) enum TypeCode {
        Unknown,
        Name(Name),
        /// `module.name`
        Qualified { module: Name, name: Name },
        /// `base[arguments]`
        Apply { base: Box<TypeCode>, arguments: Vec<TypeCode> },
        /// A non-type argument, e.g. `N + 1` in `Matrix[N + 1, int]`.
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
        /// `None` for parameters typed solely by their default value.
        pub ty: Option<TypeCode>,
        /// Type inferred from a literal default.
        pub default: Option<TypeCode>,
        /// Short default expression retained for later type inference.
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
        /// Conditional on a `when` branch.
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
        /// Compiler intrinsic such as `int`.
        Magic,
        Concept,
        Unknown,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum RoutineKind { Proc, Func, Method, Converter, Iterator, Template, Macro }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum Keyword { Let, Var, Const }

    /// A template can both consume the caller's value and bind a new one under its name.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub(crate) struct Injection {
        pub is_inner: bool,
        pub reads_input: bool,
    }

    #[derive(Debug, Clone, PartialEq)]
    pub(crate) struct Routine {
        pub kind: RoutineKind,
        pub parameters: Vec<Parameter>,
        pub result: Option<TypeCode>,
        /// Pragma macros can rewrite the entire routine.
        pub macros: Vec<Name>,
        pub has_body: bool,
        /// Fixed names injected into the caller's scope.
        pub injects: Vec<Name>,
        /// Argument positions declared as names, in parameter order.
        pub declares: Vec<(u32, Injection)>,
        /// Argument positions that may introduce names.
        pub hides: Vec<u32>,
        /// Arguments used at least once outside the scope of some `declares` binding.
        pub blind: Vec<u32>,
        /// Injected names exceeded the tracking limit.
        pub is_vast: bool,
        /// Other names in the template and whether each could be passed to another template.
        pub uses: Vec<(Name, bool)>,
        /// Short routine body retained for return type inference.
        pub code: Option<Box<str>>,
    }

    #[derive(Debug, Clone, PartialEq)]
    pub(crate) enum ValueCode {
        Expression(Box<str>),
        /// Head of a long `T(field: value, ...)` call, not yet resolved to a type.
        Constructor(Name),
    }

    #[derive(Debug, Clone, PartialEq)]
    pub(crate) enum What {
        Variable {
            keyword: Keyword,
            ty: Option<TypeCode>,
            code: Option<ValueCode>,
            /// Tuple destructuring indices, outermost first.
            path: Vec<u32>,
        },
        Type(Body),
        Routine(Box<Routine>),
    }

    /// A branch of a file-local `when`.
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

    /// Import filter on module names.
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
        /// Local module name after aliasing.
        pub name: Name,
        pub choice: Choice,
        /// `{.all.}` exposes private names in the imported module.
        pub with_private: bool,
        /// Conditional on a `when` branch.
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
        /// Conditional on a `when` branch.
        pub is_maybe: bool,
    }

    #[derive(Debug, Clone, PartialEq, Default)]
    pub struct Facts {
        pub(crate) imports: Vec<Import>,
        pub(crate) includes: Vec<Include>,
        pub(crate) exports: Vec<Export>,
        pub(crate) items: Vec<Item>,
        /// Module search paths relative to the configuration directory.
        pub(crate) paths: Vec<Box<str>>,
        /// A local value (`None`) or a routine's maximum argument count.
        /// `u32::MAX` leaves variadic and unknown signatures unrestricted.
        pub(crate) locals: Vec<(Name, Option<u32>)>,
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
    pub(crate) fn says(&self) -> Option<&TypeCode> {
        self.ty.as_ref().or(self.default.as_ref())
    }
}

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
    /// Constraint in `typedesc[T]`; absent for bare `typedesc`.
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

    pub(crate) fn tuple_fields<'f>(&'f self, found: &mut dyn FnMut(&'f [TupleField], &'f Ident)) {
        // Both deserialization and lowering bound recursion depth.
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
    /// Item name first, then nested declarations. Project indexing and file
    /// resolution must use the same order to assign matching symbols.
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

    pub(crate) fn excludes(&self, other: &Self) -> bool {
        excludes(&self.branches, &other.branches)
    }
}

/// A declaration is unconditional only if every enclosing `when` covers all
/// alternatives, including `else`.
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

/// Branch paths run outermost first. Only the first divergence can prove exclusion.
pub(crate) fn excludes(one: &[Branch], other: &[Branch]) -> bool {
    let mut both = one.iter().zip(other);
    let different = both.find(|(one, other)| one != other);
    different.is_some_and(|(one, other)| one.when == other.when)
}
