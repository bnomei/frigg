//! Bounded PHP types for member lookup and flow inference. Class names use case-insensitive
//! identities; arrays retain element types and, when available, individual keys.

use frigg_scip::{Name, stored};
use smallvec::SmallVec;

/// Bound structural growth from nested generic substitutions and unions.
pub(crate) const MAX_SIZE: usize = 64;

pub(crate) const MAX_TEMPLATES: usize = 50;

const MAX_ALTERNATIVES: usize = 12;

stored! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub enum Scope { Class, Function }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum Ty {
        Unknown,
        /// No possible value, e.g. the result of `exit`.
        Never,
        /// Includes `null` and numbers; excludes strings that may name classes.
        Scalar,
        /// An unknown string may name any class.
        AnyText,
        /// String literal retained as a potential class name.
        Text(Text),
        Class((Name, Vec<Ty>)),
        /// Late-bound `static` or `$this` with optional generic arguments.
        Static(Vec<Ty>),
        /// Trait-relative `self` binds to the consuming class.
        Own,
        /// `parent` in a trait.
        Parent,
        Parameter((Scope, Name)),
        /// Keys and values.
        Array(Box<(Ty, Ty)>),
        /// An array with known keys.
        Shape(Vec<(Name, Ty)>),
        /// Class-string carrying the represented object type.
        ClassName(Box<Ty>),
        Callable((Vec<Ty>, Box<Ty>)),
        Union(Vec<Ty>),
        Intersection(Vec<Ty>),
        Conditional(Box<Conditional>),
        /// Framework-specific markers supplied by `std/laravel.php`.
        Related((Related, Box<Ty>)),
    }

    /// Laravel type projections interpreted by the framework resolver.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Related {
        /// A model's default single-instance factory.
        Factory,
        Builder,
        Collection,
        Model,
        /// Factory configured for one instance.
        One,
        /// Factory configured for multiple instances.
        Many,
        /// Model or collection according to the factory's cardinality.
        Made,
        /// Authenticated user model, independent of any receiver.
        User,
        /// Conditional test only; excludes `null`, arrays and callables.
        Number,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct Text {
        /// Candidate class identity if this literal is used as a class name.
        pub class: Name,
        /// A namespace separator is evidence that a string denotes a class.
        pub is_qualified: bool,
    }

    /// A result that depends on an argument, as in `($name is null ? static : string)`.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Conditional {
        pub subject: Subject,
        pub test: Ty,
        /// Distinguish a literal `null` test from other scalar tests.
        pub is_null: bool,
        pub is_negated: bool,
        pub yes: Ty,
        pub no: Ty,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum Subject {
        /// A parameter of the function, without `$`.
        Argument(Name),
        Type(Ty),
    }
}

/// Case-insensitive lookup key for PHP classes, functions and methods.
pub(crate) fn class_name(name: &str) -> Name {
    if !name.bytes().any(|byte| byte.is_ascii_uppercase()) {
        return Name::of(name);
    }
    let mut folded = SmallVec::<[u8; 64]>::from_slice(name.as_bytes());
    folded.make_ascii_lowercase();
    Name::of(str::from_utf8(&folded).expect("ASCII folding preserves UTF-8"))
}

impl Ty {
    pub(crate) fn class(name: Name) -> Self {
        Self::Class((name, Vec::new()))
    }

    pub(crate) fn of_php(name: &str) -> Self {
        Self::class(class_name(name))
    }

    pub(crate) fn text(text: &str) -> Self {
        let name = text.trim_start_matches('\\');
        match name.is_empty() {
            true => Self::Scalar,
            false => Self::Text(Text {
                class: class_name(name),
                is_qualified: text.contains('\\'),
            }),
        }
    }

    pub(crate) fn array(key: Self, value: Self) -> Self {
        Self::Array(Box::new((key, value))).limited()
    }

    pub(crate) fn any_array() -> Self {
        Self::Array(Box::new((Self::Unknown, Self::Unknown)))
    }

    fn add_size(&self, size: &mut usize) {
        *size += 1;
        if *size > MAX_SIZE {
            return;
        }
        match self {
            Self::Unknown
            | Self::Never
            | Self::Scalar
            | Self::AnyText
            | Self::Text(_)
            | Self::Own
            | Self::Parent
            | Self::Parameter(..) => {}
            Self::Class((_, parts))
            | Self::Static(parts)
            | Self::Union(parts)
            | Self::Intersection(parts) => {
                parts.iter().for_each(|part| part.add_size(size));
            }
            Self::Array(parts) => {
                parts.0.add_size(size);
                parts.1.add_size(size);
            }
            Self::Shape(parts) => parts.iter().for_each(|(_, part)| part.add_size(size)),
            Self::ClassName(part) | Self::Related((_, part)) => part.add_size(size),
            Self::Callable((parts, result)) => {
                parts.iter().for_each(|part| part.add_size(size));
                result.add_size(size);
            }
            Self::Conditional(conditional) => {
                if let Subject::Type(ty) = &conditional.subject {
                    ty.add_size(size);
                }
                conditional.test.add_size(size);
                conditional.yes.add_size(size);
                conditional.no.add_size(size);
            }
        }
    }

    /// Estimate copy cost from the bounded component count.
    pub(crate) fn work(&self) -> usize {
        self.size() * 4
    }

    /// Count components only until the size limit is exceeded.
    pub(crate) fn size(&self) -> usize {
        let mut size = 0;
        self.add_size(&mut size);
        size
    }

    pub(crate) fn is_small(&self) -> bool {
        self.size() <= MAX_SIZE
    }

    /// Widen oversized types while retaining the outer class, array or callable when possible.
    pub(crate) fn limited(self) -> Self {
        if self.is_small() {
            return self;
        }
        match self {
            Self::Class((name, parts)) if parts.len() < MAX_SIZE => {
                Self::Class((name, vec![Self::Unknown; parts.len()]))
            }
            Self::Static(parts) if parts.len() < MAX_SIZE => {
                Self::Static(vec![Self::Unknown; parts.len()])
            }
            Self::Array(_) | Self::Shape(_) => Self::any_array(),
            Self::Callable(_) => Self::Callable((Vec::new(), Box::new(Self::Unknown))),
            _ => Self::unclear(),
        }
    }

    /// Preserve an unreadable declaration as a sentinel. Unlike `Unknown`, it blocks fallback
    /// to a competing declaration.
    pub(crate) fn unclear() -> Self {
        // `?` cannot collide with a valid PHP class name.
        Self::class(Name::of("?"))
    }

    pub(crate) fn is_plain(&self) -> bool {
        self.alternatives().iter().all(|part| {
            matches!(
                part,
                Self::Scalar | Self::AnyText | Self::Text(_) | Self::Never
            )
        })
    }

    /// Approximate non-null narrowing by removing the shared scalar alternative.
    pub(crate) fn without_null(&self) -> Self {
        let parts = self.alternatives().iter();
        Self::union(parts.filter(|part| **part != Self::Scalar).cloned())
    }

    pub(crate) fn is_unknown(&self) -> bool {
        matches!(self, Self::Unknown)
    }

    pub(crate) fn alternatives(&self) -> &[Self] {
        match self {
            Self::Union(parts) => parts,
            other => std::slice::from_ref(other),
        }
    }

    /// Flatten unions, widening to unknown on an unknown arm or too many alternatives.
    pub(crate) fn union(parts: impl IntoIterator<Item = Self>) -> Self {
        let mut all = Vec::<Self>::new();
        for part in parts {
            let parts = match part {
                Self::Union(parts) => parts,
                part => vec![part],
            };
            for part in parts {
                if part.is_unknown() {
                    return Self::Unknown;
                }
                if !Self::add_alternative(&mut all, part) {
                    return Self::Unknown;
                }
            }
        }
        match all.len() {
            0 => Self::Never,
            1 => all.remove(0),
            _ => Self::Union(all).limited(),
        }
    }

    pub(crate) fn or(self, other: Self) -> Self {
        if self == other {
            return self;
        }
        Self::union([self, other])
    }

    fn add_alternative(all: &mut Vec<Self>, part: Self) -> bool {
        if part == Self::Never || all.contains(&part) {
            return true;
        }
        for known in all.iter_mut() {
            match (&mut *known, &part) {
                (Self::Class((name, parts)), Self::Class((other, others))) if name == other => {
                    // Merge instantiations positionally only when their arities match.
                    if parts.len() == others.len() {
                        for (part, other) in parts.iter_mut().zip(others) {
                            *part = std::mem::replace(part, Self::Never).or(other.clone());
                        }
                    } else {
                        *parts = vec![Self::Unknown; parts.len().max(others.len())];
                    }
                    return true;
                }
                (Self::Array(_) | Self::Shape(_), Self::Array(_) | Self::Shape(_)) => {
                    let one = std::mem::replace(known, Self::Never);
                    *known = Self::merge_arrays(one, part);
                    return true;
                }
                (Self::AnyText, Self::Text(_)) => return true,
                _ => {}
            }
        }
        if part == Self::AnyText {
            all.retain(|known| !matches!(known, Self::Text(_)));
        }
        if all.len() == MAX_ALTERNATIVES {
            return false;
        }
        all.push(part);
        true
    }

    fn merge_arrays(one: Self, other: Self) -> Self {
        match (one, other) {
            (Self::Shape(mut one), Self::Shape(other)) => {
                for (key, value) in other {
                    match one.iter_mut().find(|(known, _)| *known == key) {
                        Some((_, known)) => {
                            let old = std::mem::replace(known, Self::Never);
                            *known = old.or(value);
                        }
                        None => one.push((key, value)),
                    }
                }
                Self::Shape(one).limited()
            }
            (one, other) => {
                let (one_key, one_value) = one.items();
                let (key, value) = other.items();
                Self::array(one_key.or(key), one_value.or(value))
            }
        }
    }

    pub(crate) fn items(self) -> (Self, Self) {
        match self {
            Self::Array(parts) => *parts,
            Self::Shape(parts) => {
                let values = parts.into_iter().map(|(_, value)| value);
                (Self::AnyText, Self::union(values))
            }
            _ => (Self::Unknown, Self::Unknown),
        }
    }

    /// Substitute outermost types first. Returning `None` descends into the current type.
    pub(crate) fn map(&self, replace: &mut impl FnMut(&Self) -> Option<Self>) -> Self {
        if let Some(replaced) = replace(self) {
            return replaced;
        }
        match self {
            Self::Unknown
            | Self::Never
            | Self::Scalar
            | Self::AnyText
            | Self::Text(_)
            | Self::Own
            | Self::Parent
            | Self::Parameter(..) => self.clone(),
            Self::Static(parts) => {
                Self::Static(parts.iter().map(|part| part.map(replace)).collect())
            }
            Self::Class((name, parts)) => {
                Self::Class((*name, parts.iter().map(|part| part.map(replace)).collect()))
            }
            Self::Array(parts) => {
                Self::Array(Box::new((parts.0.map(replace), parts.1.map(replace))))
            }
            Self::Shape(parts) => {
                let parts = parts.iter().map(|(key, part)| (*key, part.map(replace)));
                Self::Shape(parts.collect())
            }
            Self::ClassName(part) => Self::ClassName(Box::new(part.map(replace))),
            Self::Related((kind, part)) => Self::Related((*kind, Box::new(part.map(replace)))),
            Self::Callable((parts, result)) => Self::Callable((
                parts.iter().map(|part| part.map(replace)).collect(),
                Box::new(result.map(replace)),
            )),
            Self::Union(parts) => Self::union(parts.iter().map(|part| part.map(replace))),
            Self::Intersection(parts) => {
                Self::intersection(parts.iter().map(|part| part.map(replace)))
            }
            Self::Conditional(conditional) => {
                let Conditional {
                    subject,
                    test,
                    is_null,
                    is_negated,
                    yes,
                    no,
                } = &**conditional;
                Self::Conditional(Box::new(Conditional {
                    subject: match subject {
                        Subject::Argument(name) => Subject::Argument(*name),
                        Subject::Type(ty) => Subject::Type(ty.map(replace)),
                    },
                    test: test.map(replace),
                    is_null: *is_null,
                    is_negated: *is_negated,
                    yes: yes.map(replace),
                    no: no.map(replace),
                }))
            }
        }
    }

    pub(crate) fn intersection(parts: impl IntoIterator<Item = Self>) -> Self {
        let mut all = Vec::<Self>::new();
        for part in parts {
            let parts = match part {
                Self::Intersection(parts) => parts,
                part => vec![part],
            };
            for part in parts {
                // An unresolved constituent may define the selected member; do not drop it.
                if part == Self::unclear() {
                    return part;
                }
                if all.len() == MAX_ALTERNATIVES {
                    return Self::Unknown;
                }
                if !all.contains(&part) {
                    all.push(part);
                }
            }
        }
        match all.len() {
            1 => all.remove(0),
            _ => Self::Intersection(all).limited(),
        }
    }

    pub(crate) fn has(&self, is_wanted: &mut impl FnMut(&Self) -> bool) -> bool {
        let mut found = false;
        let _ = self.map(&mut |part| {
            found |= is_wanted(part);
            found.then_some(Self::Never)
        });
        found
    }
}
