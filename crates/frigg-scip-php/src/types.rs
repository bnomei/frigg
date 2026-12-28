//! What a value can be.
//!
//! Only what decides about members counts: the class of an object, and what is inside of an array.
//!
//! Classes are known by [`class_name`], so types need no texts.

use frigg_scip::{Name, stored};

/// How many parts a type can have. Types grow with every step that puts one into another, and
/// nothing useful comes from larger ones.
pub(crate) const MAX_SIZE: usize = 64;

/// How many type parameters a class or function can have. All of them fit into a type.
pub(crate) const MAX_TEMPLATES: usize = 50;

/// How many alternatives a type can have.
const MAX_ALTERNATIVES: usize = 12;

stored! {
    /// Where a type parameter belongs to.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub enum Scope { Class, Function }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum Ty {
        /// Could be anything.
        Unknown,
        /// Nothing ever has this type, such as the value of `exit`.
        Never,
        /// Numbers, `null` and everything else that has no members and names no class.
        Scalar,
        /// A text that is not known. It can be the name of any class.
        AnyText,
        /// A text that the code spells out. It can be the name of a class.
        Text(Text),
        /// An object of a class, with what its type parameters stand for.
        Class((Name, Vec<Ty>)),
        /// `static` and `$this`, with what the type parameters stand for if the code says it.
        Static(Vec<Ty>),
        /// `self` in a trait, which is the class that uses it.
        Own,
        /// `parent` in a trait.
        Parent,
        Parameter((Scope, Name)),
        /// Keys and values.
        Array(Box<(Ty, Ty)>),
        /// An array with known keys.
        Shape(Vec<(Name, Ty)>),
        /// The name of a class as a text.
        ClassName(Box<Ty>),
        /// Parameters and result.
        Callable((Vec<Ty>, Box<Ty>)),
        Union(Vec<Ty>),
        Intersection(Vec<Ty>),
        Conditional(Box<Conditional>),
        /// What Laravel finds for a class. Only `std/laravel.php` has it.
        Related((Related, Box<Ty>)),
    }

    /// What Laravel finds for a model or a factory, see `laravel.rs`.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Related {
        /// The factory of a model. It makes one object.
        Factory,
        /// What the queries for a model are made with.
        Builder,
        /// What holds several objects of a model.
        Collection,
        /// The model of a factory.
        Model,
        /// The same factory, but it makes one object.
        One,
        /// The same factory, but it makes several objects.
        Many,
        /// What a factory makes.
        Made,
        /// The model for who is logged in. It belongs to no class.
        User,
        /// Not `null`, an array or a function. This is only the test of a condition.
        Number,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct Text {
        /// What the text would mean as the name of a class.
        pub class: Name,
        /// Whether it has a `\` inside, as hardly anything but the name of a class does.
        pub is_qualified: bool,
    }

    /// A result that depends on an argument, as in `($name is null ? static : string)`.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Conditional {
        pub subject: Subject,
        pub test: Ty,
        /// Whether the test is for `null`.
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

/// The name of something for which PHP does not tell upper and lower case apart. That is so for
/// classes, functions and methods.
pub(crate) fn class_name(name: &str) -> Name {
    match name.bytes().any(|byte| byte.is_ascii_uppercase()) {
        true => Name::of(&name.to_ascii_lowercase()),
        false => Name::of(name),
    }
}

impl Ty {
    pub(crate) fn class(name: Name) -> Self {
        Self::Class((name, Vec::new()))
    }

    /// A class that PHP itself declares.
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

    /// Adds the number of parts, and stops soon after the limit.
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

    /// What it takes to copy the type, in steps of the budget. Most parts take memory of their own.
    /// Of a type that is too large, only the first ones count.
    pub(crate) fn work(&self) -> usize {
        self.size() * 4
    }

    /// The number of parts, up to a little more than [`MAX_SIZE`].
    pub(crate) fn size(&self) -> usize {
        let mut size = 0;
        self.add_size(&mut size);
        size
    }

    pub(crate) fn is_small(&self) -> bool {
        self.size() <= MAX_SIZE
    }

    /// The type itself. If it is too large, what is inside of it is unknown.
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

    /// Something that is declared, but too deep or too large to be read. Other than
    /// [`Ty::Unknown`], it does not give way to what else is declared.
    pub(crate) fn unclear() -> Self {
        // No class has this name.
        Self::class(Name::of("?"))
    }

    /// Whether it has no members, and is no array and no name that `::class` gives.
    pub(crate) fn is_plain(&self) -> bool {
        self.alternatives().iter().all(|part| {
            matches!(
                part,
                Self::Scalar | Self::AnyText | Self::Text(_) | Self::Never
            )
        })
    }

    /// What is left of it if it is not `null`.
    pub(crate) fn without_null(&self) -> Self {
        let parts = self.alternatives().iter();
        Self::union(parts.filter(|part| **part != Self::Scalar).cloned())
    }

    pub(crate) fn is_unknown(&self) -> bool {
        matches!(self, Self::Unknown)
    }

    /// The alternatives of a union, or the type itself.
    pub(crate) fn alternatives(&self) -> &[Self] {
        match self {
            Self::Union(parts) => parts,
            other => std::slice::from_ref(other),
        }
    }

    /// Any of the types.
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

    /// Returns false if there are too many.
    fn add_alternative(all: &mut Vec<Self>, part: Self) -> bool {
        if part == Self::Never || all.contains(&part) {
            return true;
        }
        for known in all.iter_mut() {
            match (&mut *known, &part) {
                (Self::Class((name, parts)), Self::Class((other, others))) if name == other => {
                    // The same class with different parts.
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

    /// The keys and values of an array.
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

    /// Replaces parts from the outside in. `replace` returns `None` for parts to look into.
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

    /// All of the types at once.
    pub(crate) fn intersection(parts: impl IntoIterator<Item = Self>) -> Self {
        let mut all = Vec::<Self>::new();
        for part in parts {
            let parts = match part {
                Self::Intersection(parts) => parts,
                part => vec![part],
            };
            for part in parts {
                // The other parts have the same members, but not the ones that are used.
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

    /// Whether the type mentions something that only a call can settle.
    pub(crate) fn has(&self, is_wanted: &mut impl FnMut(&Self) -> bool) -> bool {
        let mut found = false;
        // The result is thrown away.
        let _ = self.map(&mut |part| {
            found |= is_wanted(part);
            found.then_some(Self::Never)
        });
        found
    }
}
