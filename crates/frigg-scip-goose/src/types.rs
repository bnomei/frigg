//! Types, as far as they are needed to find fields and to tell overloads apart.

use std::sync::Arc;

use frigg_scip::{Key, Name, stored, written};

/// A type with more parts is not known. Code can make types that grow with every line, and those of
/// real projects have ten parts at most. It also ends every function here that calls itself.
const MAX_PARTS: usize = 64;

stored! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub enum Scalar { Bool, Varint, I8, I16, I32, I64, U8, U16, U32, U64, F32, F64 }

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub enum ListKind {
        /// `T[4]`
        Fixed,
        /// `T[]`
        Sequential,
        /// `T[..4]`
        Limited,
        /// `T[>..]`
        Growing,
        /// `T[>..<]`
        Resizable,
        /// `T[:]`
        Slice,
    }
}

written! {
    #[derive(Debug, Clone, PartialEq)]
    pub enum Type {
        Unknown,
        Scalar(Scalar),
        /// A number, but it is not known which.
        Number,
        /// A constant that takes the type of what is around it, or else is an `i64`.
        Integer,
        /// The same for `f64`.
        Float,
        Null,
        Function,
        /// A type parameter of the declaration that contains the type.
        Parameter(u32),
        Named(Named),
        Variant(Variant),
        List(List),
        Reference(Arc<Type>),
        Optional(Arc<Type>),
        /// What a list has in it, where only the call tells which list.
        Element(Arc<Type>),
    }

    /// A struct or an enum.
    #[derive(Debug, Clone, PartialEq)]
    pub struct Named {
        pub key: Key,
        /// The one that declares it, or that of the empty name.
        pub namespace: Name,
        pub is_enum: bool,
        pub is_outside: bool,
        /// `Shape..` instead of `Shape`
        pub is_variable: bool,
        pub arguments: Arc<[Type]>,
    }

    /// `Shape.Circle`
    #[derive(Debug, Clone, PartialEq)]
    pub struct Variant {
        pub of: Named,
        pub key: Key,
    }

    #[derive(Debug, Clone, PartialEq)]
    pub struct List {
        pub kind: ListKind,
        pub element: Arc<Type>,
    }
}

/// How well an argument fits a parameter. Lower ranks win.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fit {
    pub best: u8,
    /// `None` if it possibly does not fit at all.
    pub worst: Option<u8>,
}

pub const EXACT: u8 = 0;
pub const GENERIC: u8 = 1;
const CONVERTED: u8 = 2;
/// An integer for a floating-point number, which is tried after everything else.
pub const TO_FLOAT: u8 = 3;

impl Fit {
    pub const EXACT: Self = Self::always(EXACT);

    const fn always(rank: u8) -> Self {
        Self {
            best: rank,
            worst: Some(rank),
        }
    }

    const fn maybe(best: u8) -> Self {
        Self { best, worst: None }
    }

    /// A call is as good as its worst argument.
    pub fn and(self, other: Self) -> Self {
        Self {
            best: self.best.max(other.best),
            worst: self
                .worst
                .zip(other.worst)
                .map(|(one, other)| one.max(other)),
        }
    }

    pub fn unsure(self) -> Self {
        Self::maybe(self.best)
    }
}

impl Scalar {
    fn is_float(self) -> bool {
        matches!(self, Self::F32 | Self::F64)
    }

    /// Bits of an integer, and whether it can be negative.
    fn integer(self) -> Option<(u8, bool)> {
        Some(match self {
            Self::I8 => (8, true),
            Self::I16 => (16, true),
            Self::I32 => (32, true),
            Self::I64 | Self::Varint => (64, true),
            Self::U8 => (8, false),
            Self::U16 => (16, false),
            Self::U32 => (32, false),
            Self::U64 => (64, false),
            Self::Bool | Self::F32 | Self::F64 => return None,
        })
    }

    /// Whether every value of this type is also one of the other, so that no cast is needed.
    fn widens_to(self, other: Self) -> bool {
        match (self.integer(), other.integer()) {
            (Some((bits, is_signed)), Some((other_bits, other_signed))) => {
                bits < other_bits && (is_signed == other_signed || other_signed)
            }
            _ => self == Self::F32 && other == Self::F64,
        }
    }
}

impl Type {
    pub const BOOL: Self = Self::Scalar(Scalar::Bool);
    pub const I64: Self = Self::Scalar(Scalar::I64);
    pub const F64: Self = Self::Scalar(Scalar::F64);

    pub fn list(kind: ListKind, element: Self) -> Self {
        let element = Arc::new(element);
        Self::List(List { kind, element }).if_small()
    }

    pub fn bytes(kind: ListKind) -> Self {
        Self::list(kind, Self::Scalar(Scalar::U8))
    }

    pub fn reference(self) -> Self {
        match self {
            // There are no references to references.
            Self::Reference(_) | Self::Optional(_) | Self::Unknown => self,
            other => Self::Reference(Arc::new(other)).if_small(),
        }
    }

    pub fn optional(self) -> Self {
        match self {
            Self::Optional(_) => self,
            Self::Reference(inner) => Self::Optional(inner),
            other => Self::Optional(Arc::new(other)).if_small(),
        }
    }

    pub fn named(named: Named) -> Self {
        Self::Named(named).if_small()
    }

    pub fn variant(of: Named, key: Key) -> Self {
        Self::Variant(Variant { of, key }).if_small()
    }

    fn if_small(self) -> Self {
        let mut left = MAX_PARTS;
        if self.takes(&mut left) {
            self
        } else {
            Self::Unknown
        }
    }

    /// Takes one for every part. False if there were not enough.
    fn takes(&self, left: &mut usize) -> bool {
        if *left == 0 {
            return false;
        }
        *left -= 1;
        let mut all = |arguments: &[Self]| arguments.iter().all(|part| part.takes(left));
        match self {
            Self::Named(named) => all(&named.arguments),
            Self::Variant(variant) => all(&variant.of.arguments),
            Self::List(list) => list.element.takes(left),
            Self::Reference(inner) | Self::Optional(inner) | Self::Element(inner) => {
                inner.takes(left)
            }
            _ => true,
        }
    }

    /// What is behind references, which code never has to write.
    pub fn target(&self) -> &Self {
        let mut at = self;
        while let Self::Reference(inner) | Self::Optional(inner) = at {
            at = inner;
        }
        at
    }

    /// The struct or enum that the project declares, if this is a value of one.
    pub fn declared(&self) -> Option<Key> {
        match self.target() {
            Self::Named(named) => (!named.is_outside).then_some(named.key),
            Self::Variant(variant) => (!variant.of.is_outside).then_some(variant.key),
            _ => None,
        }
    }

    /// Slices are no arrays: functions of the project with the names of built-in ones come first
    /// for them.
    pub fn is_array(&self) -> bool {
        matches!(self.target(), Self::List(list) if list.kind != ListKind::Slice)
    }

    /// What indexes and loops get from a list.
    pub fn element(&self) -> Self {
        match self.target() {
            Self::List(list) => (*list.element).clone(),
            Self::Parameter(_) | Self::Element(_) => {
                Self::Element(Arc::new(self.clone())).if_small()
            }
            _ => Self::Unknown,
        }
    }

    /// The type of a variable that starts with a value of this type.
    pub fn stored(self) -> Self {
        match self {
            Self::Integer | Self::Scalar(Scalar::Varint) => Self::I64,
            Self::Float => Self::F64,
            Self::Null => Self::Unknown,
            other => other,
        }
    }

    /// Puts types in the place of the type parameters.
    pub fn with(&self, arguments: &[Self]) -> Self {
        let inner = |inner: &Arc<Self>| inner.with(arguments);
        let named = |named: &Named| Named {
            arguments: named
                .arguments
                .iter()
                .map(|part| part.with(arguments))
                .collect(),
            ..named.clone()
        };
        match self {
            Self::Parameter(number) => {
                let argument = arguments.get(*number as usize);
                argument.cloned().unwrap_or(Self::Unknown)
            }
            Self::Named(of) => Self::named(named(of)),
            Self::Variant(variant) => Self::variant(named(&variant.of), variant.key),
            Self::List(list) => Self::list(list.kind, inner(&list.element)),
            Self::Reference(of) => match inner(of) {
                Self::Unknown => Self::Unknown,
                other => other.reference(),
            },
            Self::Optional(of) => inner(of).optional(),
            Self::Element(of) => inner(of).element(),
            other => other.clone(),
        }
    }

    /// Whether this and another type are certainly the same.
    pub fn is_same(&self, other: &Self) -> bool {
        self.equals(other).is_some_and(|fit| fit.worst.is_some())
    }

    pub fn mentions(&self, parameter: u32) -> bool {
        self.has(&|part| matches!(part, Self::Parameter(number) if *number == parameter))
    }

    /// Whether it is or contains a type that only the project knows.
    pub fn is_of_project(&self) -> bool {
        self.has(&|part| match part {
            Self::Named(named) => !named.is_outside,
            Self::Variant(variant) => !variant.of.is_outside,
            _ => false,
        })
    }

    /// Whether this or a part of it is what the function looks for.
    fn has(&self, is_wanted: &impl Fn(&Self) -> bool) -> bool {
        let any = |arguments: &[Self]| arguments.iter().any(|part| part.has(is_wanted));
        is_wanted(self)
            || match self {
                Self::Named(named) => any(&named.arguments),
                Self::Variant(variant) => any(&variant.of.arguments),
                Self::List(list) => list.element.has(is_wanted),
                Self::Reference(inner) | Self::Optional(inner) | Self::Element(inner) => {
                    inner.has(is_wanted)
                }
                _ => false,
            }
    }

    /// Finds out what the type parameters in this type of a parameter stand for. False if an
    /// argument contradicts another one.
    pub fn bind(&self, argument: &Self, bound: &mut [Self]) -> bool {
        match (self, argument) {
            (Self::Parameter(number), _) => {
                let Some(bound) = bound.get_mut(*number as usize) else {
                    return true;
                };
                if *bound == Self::Unknown {
                    *bound = argument.clone().stored();
                    return true;
                }
                // Constants take the type that others give.
                matches!(argument, Self::Integer | Self::Float)
                    || bound.target().equals(argument.target()).is_some()
            }
            (Self::Reference(inner) | Self::Optional(inner), _) => match argument {
                Self::Reference(argument) | Self::Optional(argument) => inner.bind(argument, bound),
                _ => inner.bind(argument, bound),
            },
            (_, Self::Reference(argument) | Self::Optional(argument)) => self.bind(argument, bound),
            (Self::List(parameter), Self::List(_) | Self::Parameter(_) | Self::Element(_)) => {
                parameter.element.bind(&argument.element(), bound)
            }
            (Self::Named(parameter), Self::Named(argument)) if parameter.key == argument.key => {
                Self::bind_all(&parameter.arguments, &argument.arguments, bound)
            }
            (Self::Variant(parameter), Self::Variant(argument))
                if parameter.key == argument.key =>
            {
                Self::bind_all(&parameter.of.arguments, &argument.of.arguments, bound)
            }
            _ => true,
        }
    }

    fn bind_all(parameters: &[Self], arguments: &[Self], bound: &mut [Self]) -> bool {
        let mut pairs = parameters.iter().zip(arguments);
        pairs.all(|(parameter, argument)| parameter.bind(argument, bound))
    }

    /// Whether an argument has exactly the type of this parameter. `None` if it certainly does not.
    fn equals(&self, argument: &Self) -> Option<Fit> {
        let all = |parameters: &[Self], arguments: &[Self]| {
            if parameters.len() != arguments.len() {
                return Some(Fit::maybe(EXACT));
            }
            let pairs = parameters.iter().zip(arguments);
            pairs
                .map(|(one, other)| one.equals(other))
                .try_fold(Fit::EXACT, |all, fit| Some(all.and(fit?)))
        };
        let same_type = |one: &Named, other: &Named| {
            let is_same = one.key == other.key && one.is_variable == other.is_variable;
            is_same.then(|| all(&one.arguments, &other.arguments))?
        };
        match (self, argument) {
            (Self::Parameter(_), Self::Unknown | Self::Parameter(_) | Self::Element(_)) => {
                Some(Fit::maybe(GENERIC))
            }
            (Self::Parameter(_), Self::Function) => Some(Fit::maybe(GENERIC)),
            (Self::Parameter(_), _) => Some(Fit::always(GENERIC)),
            (Self::Unknown | Self::Element(_), _)
            | (_, Self::Unknown | Self::Parameter(_) | Self::Element(_)) => Some(Fit::maybe(EXACT)),
            (Self::Scalar(one), Self::Scalar(other)) => (one == other).then_some(Fit::EXACT),
            (Self::Number, Self::Scalar(scalar)) | (Self::Scalar(scalar), Self::Number) => {
                (*scalar != Scalar::Bool).then_some(Fit::maybe(EXACT))
            }
            (Self::Scalar(scalar), Self::Integer) => {
                (*scalar != Scalar::Bool).then_some(Fit::maybe(EXACT))
            }
            (Self::Scalar(scalar), Self::Float) => scalar.is_float().then_some(Fit::maybe(EXACT)),
            (Self::Number, Self::Number | Self::Integer) => Some(Fit::maybe(EXACT)),
            (Self::Named(one), Self::Named(other)) => same_type(one, other),
            (Self::Variant(one), Self::Variant(other)) => {
                (one.key == other.key).then(|| all(&one.of.arguments, &other.of.arguments))?
            }
            (Self::List(one), Self::List(other)) if one.kind == other.kind => {
                let fit = one.element.equals(&other.element)?;
                // The sizes can differ.
                Some(if one.kind == ListKind::Fixed {
                    fit.unsure()
                } else {
                    fit
                })
            }
            (Self::Reference(one), Self::Reference(other))
            | (Self::Optional(one), Self::Optional(other)) => one.equals(other),
            _ => None,
        }
    }

    /// How well an argument of a type fits a parameter with this one. `None` if it certainly does
    /// not. References are left out where the compiler adds them.
    pub fn fits(&self, argument: &Self) -> Option<Fit> {
        let converted = |fit: Option<Fit>| fit.map(|fit| Fit::always(CONVERTED).and(fit));
        match (self, argument) {
            (_, Self::Null) => match self {
                Self::Optional(_) | Self::Parameter(_) | Self::Number | Self::Unknown => {
                    Some(Fit::maybe(CONVERTED))
                }
                _ => None,
            },
            (Self::Optional(one), Self::Optional(other)) => {
                // What was checked before is a reference from then on.
                one.equals(other).map(|fit| Fit {
                    worst: fit.worst.map(|_| CONVERTED),
                    ..fit
                })
            }
            (Self::Optional(one), _) => converted(one.equals(argument.target())),
            (Self::Reference(one), _) => one.equals(argument.target()),
            (Self::Parameter(_), _) => self.equals(argument),
            (_, Self::Reference(argument) | Self::Optional(argument)) => self.fits(argument),
            (Self::Scalar(one), _) => one.fits(argument),
            (Self::Named(one), Self::Named(other)) => match self.equals(argument) {
                None if one.key == other.key => {
                    let arguments = one.arguments.iter().zip(&*other.arguments);
                    let mut fits = arguments.map(|(one, other)| one.equals(other));
                    fits.all(|fit| fit.is_some())
                        .then_some(Fit::maybe(CONVERTED))
                }
                fit => fit,
            },
            // A variant is a value of its enum, but not the other way around.
            (Self::Named(one), Self::Variant(other)) => {
                (one.key == other.of.key).then_some(Fit::maybe(CONVERTED))
            }
            (Self::List(one), Self::List(other)) => {
                // `[]` has no element, and a literal can have those that the parameter wants.
                let fit = one.element.equals(&other.element)?;
                match (one.kind, other.kind) {
                    (ListKind::Fixed, ListKind::Fixed) => Some(fit.unsure()),
                    (ListKind::Fixed, _) => None,
                    (one, other) if one == other => Some(fit),
                    _ => converted(Some(fit)),
                }
            }
            _ => self.equals(argument),
        }
    }

    /// The type of `a + b` and the like.
    pub fn computed_with(&self, other: &Self) -> Self {
        let (one, other) = (self.target(), other.target());
        match (one, other) {
            (Self::Named(_) | Self::List(_), _) => one.clone(),
            (_, Self::Named(_) | Self::List(_)) => other.clone(),
            (Self::Unknown, _) | (_, Self::Unknown) => Self::Unknown,
            (Self::Integer, Self::Integer) => Self::Integer,
            (Self::Integer | Self::Float, Self::Integer | Self::Float) => Self::Float,
            (Self::Scalar(scalar), Self::Integer) | (Self::Integer, Self::Scalar(scalar)) => {
                Self::Scalar(*scalar)
            }
            (Self::Scalar(scalar), Self::Float) | (Self::Float, Self::Scalar(scalar)) => {
                if scalar.is_float() {
                    Self::Scalar(*scalar)
                } else {
                    Self::Float
                }
            }
            (Self::Scalar(one), Self::Scalar(other)) => {
                if one == other || other.widens_to(*one) || (one.is_float() && !other.is_float()) {
                    Self::Scalar(*one)
                } else if one.widens_to(*other) || other.is_float() {
                    Self::Scalar(*other)
                } else {
                    Self::Number
                }
            }
            _ => Self::Number,
        }
    }

    /// The type of something that is either of this or of the other type, such as an `if`.
    pub fn or(self, other: Self) -> Self {
        if self == other {
            return self;
        }
        match (self.target(), other.target()) {
            // All branches have the same type, or none. A payload is a value of its enum.
            (one @ (Self::Named(_) | Self::List(_)), Self::Unknown) => one.clone(),
            (Self::Unknown, other @ (Self::Named(_) | Self::List(_))) => other.clone(),
            (Self::Named(one), Self::Named(other)) if one.key == other.key => {
                Self::Named(one.clone())
            }
            (Self::Named(one), Self::Variant(other)) | (Self::Variant(other), Self::Named(one))
                if one.key == other.of.key =>
            {
                Self::Named(one.clone())
            }
            (Self::Variant(one), Self::Variant(other)) if one.of.key == other.of.key => {
                Self::Named(one.of.clone())
            }
            (Self::List(one), Self::List(other)) if one.element == other.element => {
                Self::list(ListKind::Slice, (*one.element).clone())
            }
            (one, other) if one.is_number() && other.is_number() => {
                match one.computed_with(other) {
                    Self::Scalar(scalar) => Self::Scalar(scalar),
                    other => other,
                }
            }
            _ => Self::Unknown,
        }
    }

    fn is_number(&self) -> bool {
        match self {
            Self::Scalar(scalar) => *scalar != Scalar::Bool,
            Self::Number | Self::Integer | Self::Float => true,
            _ => false,
        }
    }
}

impl Scalar {
    fn fits(self, argument: &Type) -> Option<Fit> {
        let is_float = self.is_float();
        match argument {
            Type::Scalar(other) => {
                // A varint is only a way to store a number.
                let other = if *other == Self::Varint {
                    Self::I64
                } else {
                    *other
                };
                if self == other {
                    Some(Fit::EXACT)
                } else if self == Self::Bool || other == Self::Bool {
                    None
                } else if is_float && !other.is_float() {
                    Some(Fit::always(TO_FLOAT))
                } else {
                    let is_stored = self == Self::Varint && other != Self::U64 && !other.is_float();
                    (is_stored || other.widens_to(self)).then_some(Fit::always(CONVERTED))
                }
            }
            Type::Integer => match self {
                Self::Bool => None,
                Self::I64 => Some(Fit::EXACT),
                _ if is_float => Some(Fit::always(TO_FLOAT)),
                // The constant can be too large.
                _ => Some(Fit::maybe(CONVERTED)),
            },
            Type::Float => match self {
                Self::F64 => Some(Fit::EXACT),
                _ => is_float.then_some(Fit::always(CONVERTED)),
            },
            _ => Type::Scalar(self).equals(argument),
        }
    }
}
