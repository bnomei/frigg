//! What a Python file says, as short programs for a machine with a stack of types.
//!
//! Every module, class, function and lambda is a [`Scope`]. Its header has the decorators, bases and
//! annotations, and its body the statements. [`crate::lower`] writes these programs, and
//! [`crate::machine`] runs them to find out what the names in them refer to.
//!
//! What [`crate::slice`] keeps of them are the facts of a file. Their numbers can come from a state
//! that anybody could have written. Whoever follows one has to expect that it leads nowhere.

use frigg_scip::{In, Out, Stored, Written, stored};

/// Stands for a number that is not there.
pub(crate) const NONE: u32 = u32::MAX;

/// Where a name starts in the text of the file. Its end follows from its length. Only the code of a
/// file that is resolved has places.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct At(pub u32);

impl At {
    pub(crate) const NONE: Self = Self(NONE);

    pub(crate) fn is_none(self) -> bool {
        self == Self::NONE
    }
}

/// Facts have no places, so there is nothing to compare or to keep.
impl Written for At {
    fn write(&self, _: &mut Out) {}
}

impl Stored for At {
    fn read(_: &mut In<'_>) -> Option<Self> {
        Some(Self::NONE)
    }
}

stored! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum Const {
        Unknown,
        None,
        Bool,
        Int,
        Float,
        Complex,
        Str,
        Bytes,
        Ellipsis,
        Slice,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum DisplayKind {
        List,
        Set,
        Tuple,
        /// A tuple with a part that has an unknown number of elements.
        LongTuple,
        /// Keys and values take turns.
        Dict,
        Generator,
        AsyncGenerator,
    }

    /// What a condition says about a value.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum Test {
        /// It is an instance of a class.
        Instance,
        NotInstance,
        /// It is a class with this base.
        Subclass,
    }

    /// An object that code reaches from a name.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub(crate) enum Place {
        Name(u32),
        /// A variable without a name of the current scope, also one for an attribute.
        Variable(u32),
        /// Some attributes of a name that `lower` has not looked up yet. It never leaves that
        /// module.
        Path(u32),
    }

    /// One step. A step takes its operands from the stack and puts its result there.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum Op {
        Const(Const),
        /// A name that `lower` has not looked up yet. It never leaves that module.
        Name { name: u32, at: At, hint: u32 },
        /// A variable of this scope, as it is at this point.
        Local { variable: u32, at: At },
        /// A variable of a scope around this one.
        Outer { scope: u32, variable: u32, at: At },
        /// The same for what it held where the scope is defined, see [`Scope::early`].
        Early { scope: u32, variable: u32, at: At },
        /// A name that no scope of the file binds.
        Global { name: u32, at: At },
        /// The value of an earlier definition of the same property.
        Previous { scope: u32, at: At },
        /// `chain` is the variable that holds what is known about this very attribute, for example
        /// after an assignment to it.
        Attr { name: u32, at: At, chain: Option<u32> },
        /// The arguments are in [`FileCode::arguments`]. Their values are above the callee. `place`
        /// is the object whose method is called.
        Call { first: u32, count: u32, place: Option<Place> },
        /// What is on the stack, a marker as in `pytest.mark.slow`, is called next. The project can
        /// read what its own markers get.
        Marker,
        /// `super()` without arguments.
        Super { at: At },
        Index { count: u32 },
        /// An index with a number, for tuples. Negative numbers count from the end.
        Element { number: i32 },
        /// The number leads to [`OPERATORS`]. `is_update` is for `+=` and its like.
        Binary { operator: u32, is_update: bool },
        /// `-x`, `+x` and `~x`.
        Unary,
        Not,
        Compare { count: u32 },
        /// `a if c else b`.
        Either,
        And { count: u32 },
        Or { count: u32 },
        Await,
        Yield,
        YieldFrom,
        Display { kind: DisplayKind, count: u32 },
        /// The elements of what is on the stack.
        Iterate { is_async: bool },
        /// What `with` binds.
        Enter { is_async: bool },
        /// What `except` binds.
        Caught,
        Lambda { scope: u32 },
        /// Turns the value of an annotation into the type that it stands for.
        Instantiate,
        Dup,
        Pop,

        /// Binds a name of this scope.
        Store { variable: u32, at: At },
        StoreOuter { scope: u32, variable: u32, at: At },
        /// Binds an attribute of `self`, which is on the stack above the value.
        StoreSelf { variable: u32, at: At, chain: Option<u32> },
        StoreAttr { name: u32, at: At, chain: Option<u32> },
        /// The type is below the value, if there is one.
        Declare { variable: u32, at: At, has_value: bool },
        DeclareSelf { variable: u32, at: At, has_value: bool },
        /// Puts one value for each target on the stack, the first on top. `star` is the target with
        /// a star.
        Unpack { count: u32, star: Option<u32> },
        /// Nothing is known about an attribute any more, because its object changed, or `del` took
        /// a name away.
        Forget { variable: u32 },
        /// Other code puts elements into the list or dictionary on the stack.
        Grow,
        /// Takes the tested value and then the class that it was compared with.
        Narrow { variable: u32, test: Test },
        /// Like `Narrow` before the name is looked up.
        NarrowName { name: u32, test: Test },

        /// Binds a class or function. The decorators of a class are on the stack, the one next to
        /// the class on top.
        Define { scope: u32, variable: u32, at: At, decorators: u32 },
        /// `import a.b` binds `a`, and `import a.b as c` binds `a.b`.
        Import { import: u32, variable: u32, at: At, is_first: bool },
        FromImport { import: u32, name: u32, name_at: At, variable: u32, at: At },
        /// `from a import *`
        Star { import: u32 },
        /// Only for the links of the names in the path of a module.
        ImportPath { import: u32 },

        /// Starts a set of branches.
        Split,
        /// Starts a branch.
        Then,
        /// Ends a branch. What follows is what happens without it.
        Branch,
        /// Joins the branches, and what happens without any of them if that is possible.
        Merge { falls_through: bool },
        /// Only `break` ends an endless loop.
        Loop { number: u32, is_endless: bool },
        EndLoop,
        Try,
        /// Ends what `try` protects. What follows happens after an exception anywhere in it.
        Except,
        /// Ends what comes before `finally`. What follows happens after all of it and after an
        /// exception anywhere in it.
        Finally,
        /// Ends the code after `finally`. What follows happens only without an exception.
        EndFinally,
        Break,
        Continue,
        /// `raise NotImplementedError` says that a subclass knows better.
        Raise { is_abstract: bool },
        Return { has_value: bool },

        // Only in headers.
        Base,
        /// `metaclass=...` and others.
        ClassKeyword { name: u32, at: At },
        Decorate,
        Parameter { number: u32 },
        Default { number: u32 },
        Returns,
        /// The bound of a type parameter.
        TypeParameter { variable: u32 },
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum ArgumentKind {
        Plain,
        Star,
        DoubleStar,
        Keyword,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) struct Argument {
        pub kind: ArgumentKind,
        /// Of a keyword argument.
        pub name: Option<u32>,
        pub at: At,
        /// Where the value is from, if something is known about its attributes.
        pub place: Option<Place>,
    }

    /// A variable for what is known about an attribute depends on the attributes on the way there,
    /// with one of these for each.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) struct Chain {
        pub variable: u32,
        /// The object that has the attribute.
        pub place: Place,
        pub name: u32,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub(crate) enum ScopeKind {
        Module,
        Class,
        Function,
        Lambda,
    }

    /// Yes or no answers about a scope.
    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
    pub(crate) struct Flags {
        pub bits: u32,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum VariableKind {
        /// It has no name in the code, such as what an attribute is known to hold.
        Hidden,
        /// Only this scope can use it.
        Private,
        Plain,
        Parameter,
        TypeParameter,
        /// An attribute that methods bind, but not the class itself.
        Member,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) struct Variable {
        pub name: u32,
        pub kind: VariableKind,
        /// An assignment binds it, not only an import, class or function.
        pub is_assigned: bool,
        /// Other scopes use it.
        pub is_shared: bool,
        /// Other scopes bind it, after `global` or `nonlocal`, or methods with `self.name`.
        pub is_rebound: bool,
        /// Its annotation says the type.
        pub is_declared: bool,
        /// Where its definition is.
        pub at: At,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum ParameterKind {
        Positional,
        Plain,
        Star,
        KeywordOnly,
        DoubleStar,
    }

    /// The variable of a parameter has the same number.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) struct Parameter {
        pub kind: ParameterKind,
        pub has_type: bool,
        pub has_default: bool,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub(crate) struct Scope {
        pub kind: ScopeKind,
        pub flags: Flags,
        /// The scope around it, which has a smaller number.
        pub parent: u32,
        pub name: u32,
        pub at: At,
        /// The first of the scopes that define the same thing together, such as the overloads of a
        /// function or the parts of a property.
        pub head: u32,
        pub variables: Vec<Variable>,
        pub parameters: Vec<Parameter>,
        /// Variables of scopes around this one, as pairs of both numbers in order, that get several
        /// values. The header of a scope and the body of a class run where the definition is, so
        /// they see the value from there. A function sees the name of an exception like this, because
        /// that is gone after the code that handles it.
        pub early: Vec<(u32, u32)>,
        pub chains: Vec<Chain>,
        /// The attributes that a function assigns to on any object.
        pub writes: Vec<u32>,
        /// The names of what a function calls, or of the bases of a class.
        pub calls: Vec<u32>,
        pub header: Vec<Op>,
        pub body: Vec<Op>,
    }

    /// The path of an imported module.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub(crate) struct ImportPath {
        /// The number of leading dots.
        pub level: u32,
        pub parts: Vec<(u32, At)>,
    }

    /// The code of a file. In its facts, only what other files can notice is left of it.
    #[derive(Debug, Clone, Default, PartialEq, Eq)]
    pub struct FileCode {
        pub names: Vec<Box<str>>,
        /// The first one is the module.
        pub scopes: Vec<Scope>,
        pub arguments: Vec<Argument>,
        pub imports: Vec<ImportPath>,
        /// Imports with a star, in order, and whether nothing decides if they happen.
        pub stars: Vec<(u32, bool)>,
        /// What `__all__` lists.
        pub exports: Option<Vec<u32>>,
        /// Code does something with `__all__` that this does not follow.
        pub has_open_exports: bool,
        /// Attributes that code sets on something else than `self`.
        pub set_names: Vec<u32>,
        /// Those that it sets on a module.
        pub patches: Vec<Patch>,
    }

    /// `module.name = value`
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub(crate) struct Patch {
        /// The import that binds the first name of the path to the module, and whether that name
        /// is the first part of the import.
        pub import: u32,
        pub is_first: bool,
        /// The names after what the import leads to.
        pub path: Vec<u32>,
        pub name: u32,
    }
}

/// The operators with the methods that they call: for the left side, for the right side, and for an
/// assignment such as `+=`.
pub(crate) const OPERATORS: &[(&str, [&str; 3])] = &[
    ("+", ["__add__", "__radd__", "__iadd__"]),
    ("-", ["__sub__", "__rsub__", "__isub__"]),
    ("*", ["__mul__", "__rmul__", "__imul__"]),
    ("/", ["__truediv__", "__rtruediv__", "__itruediv__"]),
    ("//", ["__floordiv__", "__rfloordiv__", "__ifloordiv__"]),
    ("%", ["__mod__", "__rmod__", "__imod__"]),
    ("**", ["__pow__", "__rpow__", "__ipow__"]),
    ("|", ["__or__", "__ror__", "__ior__"]),
    ("&", ["__and__", "__rand__", "__iand__"]),
    ("^", ["__xor__", "__rxor__", "__ixor__"]),
    ("<<", ["__lshift__", "__rlshift__", "__ilshift__"]),
    (">>", ["__rshift__", "__rrshift__", "__irshift__"]),
    ("@", ["__matmul__", "__rmatmul__", "__imatmul__"]),
];

/// The place of `|` in [`OPERATORS`].
pub(crate) const OR_OPERATOR: u32 = 7;

impl VariableKind {
    /// Whether only its own scope can use a variable.
    pub(crate) fn is_private(self) -> bool {
        matches!(self, Self::Hidden | Self::Private)
    }
}

impl Flags {
    pub(crate) const ASYNC: Self = Self { bits: 1 };
    pub(crate) const GENERATOR: Self = Self { bits: 1 << 1 };
    /// The type of the result is written down.
    pub(crate) const TYPED_RESULT: Self = Self { bits: 1 << 2 };
    pub(crate) const STATIC: Self = Self { bits: 1 << 3 };
    pub(crate) const CLASS_METHOD: Self = Self { bits: 1 << 4 };
    pub(crate) const PROPERTY: Self = Self { bits: 1 << 5 };
    pub(crate) const OVERLOAD: Self = Self { bits: 1 << 6 };
    pub(crate) const ABSTRACT: Self = Self { bits: 1 << 7 };
    /// `@name.setter` and its like.
    pub(crate) const ACCESSOR: Self = Self { bits: 1 << 8 };
    /// There are decorators that can turn the definition into something else.
    pub(crate) const DECORATED: Self = Self { bits: 1 << 9 };

    /// It hands its other keyword arguments to the same method of a base:
    /// `super().name(**others)`.
    pub(crate) const FORWARDS: Self = Self { bits: 1 << 10 };
    /// `staticmethod(name)` takes it, so its first parameter can be anything.
    pub(crate) const LOOSE: Self = Self { bits: 1 << 11 };

    /// Whether any of the others is set.
    pub(crate) fn has(self, other: Self) -> bool {
        self.bits & other.bits != 0
    }

    pub(crate) fn add(&mut self, other: Self) {
        self.bits |= other.bits;
    }
}

impl FileCode {
    /// A file about which nothing is known.
    pub(crate) fn empty() -> Self {
        Self {
            scopes: vec![Scope {
                kind: ScopeKind::Module,
                flags: Flags::default(),
                parent: NONE,
                name: NONE,
                at: At::NONE,
                head: 0,
                variables: Vec::new(),
                parameters: Vec::new(),
                early: Vec::new(),
                chains: Vec::new(),
                writes: Vec::new(),
                calls: Vec::new(),
                header: Vec::new(),
                body: Vec::new(),
            }],
            ..Self::default()
        }
    }

    /// Whether the scopes are a tree, the names exist, and calls share no arguments. That is all
    /// that nobody checks later.
    pub(crate) fn is_sound(&self) -> bool {
        let is_name = |name: u32| name == NONE || (name as usize) < self.names.len();
        let is_scope = |(number, scope): (usize, &Scope)| {
            let is_root = number == 0;
            (scope.kind == ScopeKind::Module) == is_root
                && (scope.parent == NONE) == is_root
                && (is_root || (scope.parent as usize) < number)
                && scope.head as usize <= number
                && self.scopes[scope.head as usize].parent == scope.parent
                && self.scopes[scope.head as usize].name == scope.name
                && self.scopes[scope.head as usize].kind == scope.kind
                && self.scopes[scope.head as usize].head == scope.head
                && is_name(scope.name)
                && scope.parameters.len() <= scope.variables.len()
                && scope
                    .variables
                    .iter()
                    .all(|variable| is_name(variable.name))
        };
        // Every call has arguments of its own, one after the other. Shared ones would let a small
        // state ask for any amount of work.
        let mut arguments = 0;
        let ops = self.scopes.iter();
        let mut ops = ops.flat_map(|scope| scope.header.iter().chain(&scope.body));
        let is_in_place = ops.all(|op| match *op {
            Op::Call { first, count, .. } => {
                let is_next = first as usize == arguments;
                arguments += count as usize;
                is_next
            }
            _ => true,
        });
        is_in_place
            && arguments == self.arguments.len()
            && !self.scopes.is_empty()
            && self.scopes.iter().enumerate().all(is_scope)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A small state could otherwise name the same long list of arguments in thousands of calls.
    #[test]
    fn calls_share_no_arguments() {
        let is_sound = |calls: &[(u32, u32)]| {
            let mut code = FileCode::empty();
            let argument = Argument {
                kind: ArgumentKind::Plain,
                name: None,
                at: At::NONE,
                place: None,
            };
            code.arguments = vec![argument; 3];
            let calls = calls.iter().map(|(first, count)| Op::Call {
                first: *first,
                count: *count,
                place: None,
            });
            code.scopes[0].body = calls.collect();
            code.is_sound()
        };
        assert!(is_sound(&[(0, 2), (2, 0), (2, 1)]));
        assert!(!is_sound(&[(0, 3), (0, 3)]));
        assert!(!is_sound(&[(0, 2), (1, 2)]));
        assert!(!is_sound(&[(0, 2)]));
        assert!(!is_sound(&[(0, 3), (3, u32::MAX)]));
    }
}
