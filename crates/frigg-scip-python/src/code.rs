//! Stack programs for Python module, class, function and lambda scopes. [`crate::lower`]
//! emits separate headers and bodies for [`crate::machine`] to evaluate on types.
//!
//! [`crate::slice`] retains cross-file operations as stored facts. Saved state is untrusted:
//! an index need not identify an existing entry.

use frigg_scip::{In, Out, Stored, Written, stored};

/// Sentinel for an absent index.
pub(crate) const NONE: u32 = u32::MAX;

/// Identifier start byte in the full program. Stored outlines omit positions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct At(pub u32);

impl At {
    pub(crate) const NONE: Self = Self(NONE);

    pub(crate) fn is_none(self) -> bool {
        self == Self::NONE
    }
}

/// Source offsets must not affect stored facts or incremental comparisons.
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
        /// Tuple with a variable-length segment.
        LongTuple,
        /// Alternating keys and values.
        Dict,
        Generator,
        AsyncGenerator,
    }

    /// Type narrowing predicate.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum Test {
        Instance,
        NotInstance,
        Subclass,
    }

    /// Receiver identity for tracking attribute writes.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub(crate) enum Place {
        Name(u32),
        /// Scope-local slot, possibly synthetic.
        Variable(u32),
        /// Temporary attribute path resolved before lowering completes.
        Path(u32),
    }

    /// Stack operation over inferred types and definition targets.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum Op {
        Const(Const),
        /// Temporary unresolved name used only by `lower`.
        Name { name: u32, at: At, hint: u32 },
        Local { variable: u32, at: At },
        Outer { scope: u32, variable: u32, at: At },
        /// Enclosing binding at definition time; see [`Scope::early`].
        Early { scope: u32, variable: u32, at: At },
        /// No lexical scope in the file binds this name.
        Global { name: u32, at: At },
        /// Previous definition in a property accessor group.
        Previous { scope: u32, at: At },
        /// `chain` points to the tracked value of this attribute after local writes.
        Attr { name: u32, at: At, chain: Option<u32> },
        /// Argument metadata indexes [`FileCode::arguments`]. Values sit above the callee;
        /// `place` identifies the method receiver.
        Call { first: u32, count: u32, place: Option<Place> },
        /// Project code can inspect arguments to custom pytest markers.
        Marker,
        /// `super()` without arguments.
        Super { at: At },
        Index { count: u32 },
        /// Constant tuple index; negative indices count from the end.
        Element { number: i32 },
        /// Index into [`OPERATORS`]; `is_update` selects augmented assignment.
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
        Iterate { is_async: bool },
        /// Context manager entry result bound by `with`.
        Enter { is_async: bool },
        /// Exception bound by `except`.
        Caught,
        Lambda { scope: u32 },
        /// Converts an annotation value to its represented type.
        Instantiate,
        Dup,
        Pop,

        Store { variable: u32, at: At },
        StoreOuter { scope: u32, variable: u32, at: At },
        /// The `self` receiver lies above the assigned value.
        StoreSelf { variable: u32, at: At, chain: Option<u32> },
        StoreAttr { name: u32, at: At, chain: Option<u32> },
        /// The annotation lies below the optional value on the stack.
        Declare { variable: u32, at: At, has_value: bool },
        DeclareSelf { variable: u32, at: At, has_value: bool },
        /// Push one value per target, first target on top. `star` indexes the starred target.
        Unpack { count: u32, star: Option<u32> },
        /// Invalidate an attribute after receiver mutation or a binding after `del`.
        Forget { variable: u32 },
        /// Mutation may introduce unknown container elements.
        Grow,
        /// The tested class lies above the value to narrow.
        Narrow { variable: u32, test: Test },
        /// Unresolved form of `Narrow` during lowering.
        NarrowName { name: u32, test: Test },

        /// Class decorators are stacked with the innermost on top.
        Define { scope: u32, variable: u32, at: At, decorators: u32 },
        /// `import a.b` binds `a`; `import a.b as c` binds the submodule to `c`.
        Import { import: u32, variable: u32, at: At, is_first: bool },
        FromImport { import: u32, name: u32, name_at: At, variable: u32, at: At },
        Star { import: u32 },
        /// Emits module path links without binding a variable.
        ImportPath { import: u32 },

        Split,
        Then,
        /// Save the branch outcome and restore the incoming state for alternatives.
        Branch,
        /// Join branch outcomes, optionally including the fallthrough path.
        Merge { falls_through: bool },
        /// Only `break` can exit an endless loop normally.
        Loop { number: u32, is_endless: bool },
        EndLoop,
        Try,
        /// Enter a handler after an exception at any point in the protected region.
        Except,
        /// `finally` runs on both normal and exceptional paths.
        Finally,
        /// Only normal completion continues beyond `finally`.
        EndFinally,
        Break,
        Continue,
        /// `raise NotImplementedError` marks an abstract result.
        Raise { is_abstract: bool },
        Return { has_value: bool },

        // Only in headers.
        Base,
        /// Class header keyword such as `metaclass`.
        ClassKeyword { name: u32, at: At },
        Decorate,
        Parameter { number: u32 },
        Default { number: u32 },
        Returns,
        /// Type parameter bound.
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
        /// Present for keyword arguments.
        pub name: Option<u32>,
        pub at: At,
        /// Tracked receiver for invalidating attributes across a call.
        pub place: Option<Place>,
    }

    /// One link in a tracked attribute path. Rebinding the receiver invalidates its dependents.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) struct Chain {
        pub variable: u32,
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

    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
    pub(crate) struct Flags {
        pub bits: u32,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum VariableKind {
        /// Synthetic slot, including tracked attribute values.
        Hidden,
        /// Local to this scope.
        Private,
        Plain,
        Parameter,
        TypeParameter,
        /// Attribute bound by methods but not by the class body.
        Member,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) struct Variable {
        pub name: u32,
        pub kind: VariableKind,
        /// Bound by assignment, not solely by imports or definitions.
        pub is_assigned: bool,
        /// Read by other scopes.
        pub is_shared: bool,
        /// Assigned from another scope via `global`, `nonlocal` or `self.name`.
        pub is_rebound: bool,
        /// Has an explicit type annotation.
        pub is_declared: bool,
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

    /// Parameter indices match their variable indices.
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
        /// Parents precede children in the scope table.
        pub parent: u32,
        pub name: u32,
        pub at: At,
        /// First scope in an overload or property accessor group.
        pub head: u32,
        pub variables: Vec<Variable>,
        pub parameters: Vec<Parameter>,
        /// Sorted `(scope, variable)` pairs captured at definition time. Headers and class
        /// bodies run immediately. Functions also need snapshots of exception targets,
        /// which disappear when their handlers exit.
        pub early: Vec<(u32, u32)>,
        pub chains: Vec<Chain>,
        /// Attributes assigned on any receiver.
        pub writes: Vec<u32>,
        /// Callee names for functions, base names for classes.
        pub calls: Vec<u32>,
        pub header: Vec<Op>,
        pub body: Vec<Op>,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub(crate) struct ImportPath {
        /// The number of leading dots.
        pub level: u32,
        pub parts: Vec<(u32, At)>,
    }

    /// Full resolution program or its cross-file outline in stored facts.
    #[derive(Debug, Clone, Default, PartialEq, Eq)]
    pub struct FileCode {
        pub names: Vec<Box<str>>,
        /// Scope zero is the module.
        pub scopes: Vec<Scope>,
        pub arguments: Vec<Argument>,
        pub imports: Vec<ImportPath>,
        /// Star imports in source order, with unconditionality flags.
        pub stars: Vec<(u32, bool)>,
        /// Statically known `__all__` entries.
        pub exports: Option<Vec<u32>>,
        /// Unsupported writes make the export list uncertain.
        pub has_open_exports: bool,
        /// Attributes assigned through receivers other than `self`.
        pub set_names: Vec<u32>,
        pub patches: Vec<Patch>,
    }

    /// Attribute assignment through an imported module path.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub(crate) struct Patch {
        /// Import binding the path root. `is_first` selects its first component.
        pub import: u32,
        pub is_first: bool,
        /// Remaining module path after the imported binding.
        pub path: Vec<u32>,
        pub name: u32,
    }
}

/// Operator spelling and its ordinary, reflected and in-place methods, in that order.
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

/// Index of `|` in [`OPERATORS`].
pub(crate) const OR_OPERATOR: u32 = 7;

impl VariableKind {
    pub(crate) fn is_private(self) -> bool {
        matches!(self, Self::Hidden | Self::Private)
    }
}

impl Flags {
    pub(crate) const ASYNC: Self = Self { bits: 1 };
    pub(crate) const GENERATOR: Self = Self { bits: 1 << 1 };
    pub(crate) const TYPED_RESULT: Self = Self { bits: 1 << 2 };
    pub(crate) const STATIC: Self = Self { bits: 1 << 3 };
    pub(crate) const CLASS_METHOD: Self = Self { bits: 1 << 4 };
    pub(crate) const PROPERTY: Self = Self { bits: 1 << 5 };
    pub(crate) const OVERLOAD: Self = Self { bits: 1 << 6 };
    pub(crate) const ABSTRACT: Self = Self { bits: 1 << 7 };
    /// Property accessor such as `@name.setter`.
    pub(crate) const ACCESSOR: Self = Self { bits: 1 << 8 };
    /// A decorator may replace the definition.
    pub(crate) const DECORATED: Self = Self { bits: 1 << 9 };

    /// Forwards remaining keywords to the corresponding base method via `super()`.
    pub(crate) const FORWARDS: Self = Self { bits: 1 << 10 };
    /// `staticmethod(name)` leaves the first parameter unbound.
    pub(crate) const LOOSE: Self = Self { bits: 1 << 11 };

    pub(crate) fn has(self, other: Self) -> bool {
        self.bits & other.bits != 0
    }

    pub(crate) fn add(&mut self, other: Self) {
        self.bits |= other.bits;
    }
}

impl FileCode {
    /// A module scope with no known declarations.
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

    /// Checks scope ancestry, definition groups, name indices and argument ownership before
    /// reuse. Other references still require bounds checks at the point of use.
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
        // Disjoint, contiguous argument ranges prevent a small state from amplifying work
        // by pointing many calls at one long argument list.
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
