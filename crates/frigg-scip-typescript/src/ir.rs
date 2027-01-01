//! TypeScript declarations, expressions and flow facts grouped by module and unit.
//!
//! Each file, `declare module` and `declare global` has its own [`Module`]. Within a
//! [`Unit`], declarations, types and expressions refer to each other by index. Stored
//! indices are untrusted: lookups must handle missing entries and cycles.
//!
//! Local resolution uses the full file. [`crate::facts`] can drop return expressions
//! when an annotation supplies the type, unless they identify a returned callback.

use std::sync::LazyLock;

use frigg_scip::{Name, stored};

/// Reserved index for absent entries in unit tables.
pub(crate) const NONE: u32 = 0;

pub(crate) fn some(number: u32) -> Option<u32> {
    (number != NONE).then_some(number)
}

macro_rules! words {
    ($($field:ident = $text:literal,)+) => {
        /// Precomputed names for language and library lookups.
        #[derive(Debug)]
        pub(crate) struct Words { $(pub $field: Name,)+ }

        pub(crate) static WORDS: LazyLock<Words> = LazyLock::new(|| Words {
            $($field: Name::of($text),)+
        });
    };
}

words! {
    array = "Array",
    array_like = "ArrayLike",
    async_generator = "AsyncGenerator",
    async_iterable = "AsyncIterable",
    async_iterator = "[Symbol.asyncIterator]",
    awaited = "Awaited",
    bigint = "BigInt",
    bigint_word = "bigint",
    boolean = "Boolean",
    boolean_word = "boolean",
    children = "children",
    concat_array = "ConcatArray",
    declare = "declare",
    default = "default",
    global = "global",
    global_this = "globalThis",
    module = "module",
    element = "Element",
    empty = "",
    push = "push",
    unshift = "unshift",
    export_equals = "export=",
    error = "Error",
    eval = "eval",
    function = "Function",
    function_word = "function",
    generator = "Generator",
    intrinsic_elements = "IntrinsicElements",
    iterable = "Iterable",
    iterator = "[Symbol.iterator]",
    jsx = "JSX",
    length = "length",
    next = "next",
    number = "Number",
    number_word = "number",
    object = "Object",
    object_word = "object",
    pick = "Pick",
    promise = "Promise",
    promise_like = "PromiseLike",
    props = "props",
    proto = "__proto__",
    prototype = "prototype",
    readonly_array = "ReadonlyArray",
    regexp = "RegExp",
    string = "String",
    string_word = "string",
    symbol = "Symbol",
    symbol_word = "symbol",
    then = "then",
    template_url = "templateUrl",
    this = "this",
    this_type = "ThisType",
    undefined = "undefined",
    use_callback = "useCallback",
    value = "value",
}

stored! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
    pub(crate) enum DeclKind {
        /// Sentinel at index zero.
        Nothing,
        Variable,
        Parameter,
        /// A function declaration, function expression or arrow function.
        Function,
        Class,
        Interface,
        Alias,
        Enum,
        EnumMember,
        Namespace,
        TypeParameter,
        /// Property of a class, interface, object type or object literal.
        Property,
        Method,
        Getter,
        Setter,
        Constructor,
        CallSignature,
        ConstructSignature,
        IndexSignature,
        /// `{ a: string }` as a type.
        ObjectType,
        /// `{ a: 1 }` as an expression, or the attributes of an element.
        Object,
        /// `...x` in an object.
        Spread,
        /// `(a: string) => void` as a type.
        FunctionType,
        /// `new (a: string) => T` as a type.
        ConstructorType,
        /// `import A = B.C`.
        ImportAlias,
        /// The value of `export default x` or `export = x`.
        ExportedValue,
        /// A local statement label, outside the value, type and namespace tables.
        Label,
    }
}

impl DeclKind {
    /// Namespaces in which the declaration binds its name.
    pub(crate) fn meaning(self) -> Meaning {
        match self {
            Self::Variable | Self::Parameter | Self::Function | Self::ExportedValue => {
                Meaning::VALUE
            }
            Self::Class => Meaning::VALUE.and(Meaning::TYPE),
            // `Enum.Member` is a type too.
            Self::Enum | Self::ImportAlias => Meaning::ANY,
            Self::Interface | Self::Alias | Self::TypeParameter => Meaning::TYPE,
            Self::Namespace => Meaning::VALUE.and(Meaning::NAMESPACE),
            _ => Meaning(0),
        }
    }

    pub(crate) fn is_function(self) -> bool {
        matches!(
            self,
            Self::Function
                | Self::Method
                | Self::Getter
                | Self::Setter
                | Self::Constructor
                | Self::CallSignature
                | Self::ConstructSignature
                | Self::FunctionType
                | Self::ConstructorType
        )
    }

    pub(crate) fn has_members(self) -> bool {
        matches!(
            self,
            Self::Class
                | Self::Interface
                | Self::ObjectType
                | Self::Object
                | Self::Enum
                | Self::Namespace
        )
    }
}

/// A single name can denote a value, a type and a namespace simultaneously.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Meaning(pub u8);

impl Meaning {
    pub(crate) const VALUE: Self = Self(1);
    pub(crate) const TYPE: Self = Self(2);
    pub(crate) const NAMESPACE: Self = Self(4);
    pub(crate) const ANY: Self = Self(7);

    pub(crate) fn and(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub(crate) fn overlaps(self, other: Self) -> bool {
        self.0 & other.0 != 0
    }
}

pub(crate) mod flags {
    pub(crate) const STATIC: u32 = 1;
    pub(crate) const OPTIONAL: u32 = 1 << 1;
    pub(crate) const REST: u32 = 1 << 2;
    pub(crate) const ASYNC: u32 = 1 << 3;
    pub(crate) const GENERATOR: u32 = 1 << 4;
    pub(crate) const CONST: u32 = 1 << 5;
    pub(crate) const EXPORTED: u32 = 1 << 6;
    /// Assigned to after its declaration.
    pub(crate) const REASSIGNED: u32 = 1 << 7;
    pub(crate) const ARROW: u32 = 1 << 8;
    /// Unannotated parameter eligible for contextual typing.
    pub(crate) const UNTYPED: u32 = 1 << 9;
    /// Statically known name.
    pub(crate) const NAMED: u32 = 1 << 10;
    /// Static data property initialized directly by a name: `{ a }` or `{ a: b }`.
    pub(crate) const BINDING_PROPERTY: u32 = 1 << 11;
    /// Computed name without a known key.
    pub(crate) const COMPUTED: u32 = 1 << 12;
    /// In a `.d.ts` file or behind `declare`, where everything in a namespace is exported.
    pub(crate) const AMBIENT: u32 = 1 << 13;
    /// A function or class that is part of an expression.
    pub(crate) const EXPRESSION: u32 = 1 << 14;
    /// In the body of a function, so other files cannot name it.
    pub(crate) const LOCAL: u32 = 1 << 15;
    pub(crate) const ABSTRACT: u32 = 1 << 16;
    /// `as const`, which keeps the types of literals.
    pub(crate) const AS_CONST: u32 = 1 << 17;
    /// A parameter that also declares a property.
    pub(crate) const PARAMETER_PROPERTY: u32 = 1 << 18;
    /// The attributes of an element.
    pub(crate) const ATTRIBUTES: u32 = 1 << 19;
    /// Destructuring pattern whose bindings carry the names instead of the declaration.
    pub(crate) const PATTERN: u32 = 1 << 20;
    /// Has a body or a value, so it is not only a signature.
    pub(crate) const HAS_BODY: u32 = 1 << 21;
    /// A parse gap may hide members or return values.
    pub(crate) const BROKEN: u32 = 1 << 22;
    /// Private members match by declaration identity, not just name and type.
    pub(crate) const PRIVATE: u32 = 1 << 23;
    /// A function that can end without returning a value.
    pub(crate) const ENDS: u32 = 1 << 24;
    /// Fresh returned literal, or local call result used only in its returned property.
    pub(crate) const RETURNED: u32 = 1 << 25;
    /// A stable function returned by name, directly or in a property.
    pub(crate) const RETURNED_FUNCTION: u32 = 1 << 26;
    /// Local untyped `const` or `let` initialized directly by a call (including
    /// patterns) or a bare name. Consumers must also rule out reassignment.
    pub(crate) const DIRECT_INIT: u32 = 1 << 27;
    /// A returned binding wrapping an arrow. The wrapper still needs resolution.
    pub(crate) const RETURNED_WRAPPER: u32 = 1 << 28;
    /// A returned binding picked directly from another call, without a default.
    pub(crate) const RETURNED_PICK: u32 = 1 << 29;
    /// A single result needs its callback provenance even with a return annotation.
    pub(crate) const RETURNS_CALLBACK: u32 = 1 << 30;
    /// Depends on a dynamic receiver or a writable script-global binding.
    pub(crate) const DYNAMIC_FUNCTION: u32 = 1 << 31;
    pub(crate) const CALLBACK_CANDIDATE: u32 = RETURNED_FUNCTION | RETURNED_WRAPPER | RETURNED_PICK;
}

stored! {
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub(crate) struct Decl {
        pub kind: DeclKind,
        pub flags: u32,
        /// Empty for anonymous declarations and unresolved names.
        pub name: Name,
        /// Enclosing declaration.
        pub parent: u32,
        /// The next declaration in the same block with the same name.
        pub next: u32,
        /// Head of the same-name chain, unless this declaration is first.
        pub first: u32,
        pub type_parameters: Box<[u32]>,
        /// Members of a class, namespace or object, or parameters of a function.
        pub members: Box<[u32]>,
        /// Variable or return type, alias target or type parameter constraint.
        pub ty: u32,
        /// Type parameter default or index signature key type.
        pub default_type: u32,
        /// Initializer or base class expression.
        pub value: u32,
        /// Type arguments supplied to the base class.
        pub base_arguments: Box<[u32]>,
        /// Extended or implemented interfaces.
        pub bases: Box<[u32]>,
        /// Return expressions or later assignments to an uninitialized variable.
        pub results: Box<[u32]>,
        pub yields: Box<[u32]>,
        /// Context supplying expected types for a function or object.
        pub context: u32,
    }

    /// Resolve `local` within the unit, or look up the name in enclosing namespaces
    /// starting at `within`, then in the module.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) struct Binding {
        pub name: Name,
        pub local: u32,
        pub within: u32,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub(crate) enum Keyword {
        Any,
        Unknown,
        Never,
        Void,
        Undefined,
        Null,
        String,
        Number,
        Boolean,
        BigInt,
        Symbol,
        UniqueSymbol,
        Object,
        True,
        False,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) struct Part {
        pub ty: u32,
        pub is_rest: bool,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub(crate) enum Type {
        Keyword(Keyword),
        Text(Name),
        Number(Name),
        /// The first or only part of a name.
        Name(Binding),
        /// `left.name`.
        Qualified { left: u32, name: Name },
        /// `import("x")`.
        Import(Name),
        /// A name with type arguments.
        Reference { name: u32, arguments: Box<[u32]> },
        /// `typeof x`.
        Query(u32),
        /// `typeof import("x").y`, by the name of the value.
        ValueOf(u32),
        /// An object, function or constructor type.
        Declared(u32),
        Array(u32),
        /// `readonly T[]`.
        ReadonlyArray(u32),
        Tuple(Box<[Part]>),
        Union(Box<[u32]>),
        Intersection(Box<[u32]>),
        KeyOf(u32),
        /// `object[index]`.
        Access { object: u32, index: u32 },
        Conditional {
            check: u32,
            extends: u32,
            yes: u32,
            no: u32,
            inferred: Box<[u32]>,
        },
        /// The type parameter that `infer` declares.
        Infer(u32),
        Mapped {
            parameter: u32,
            /// Key constraint in `[K in T]`.
            over: u32,
            renamed: u32,
            template: u32,
            /// `?` makes all members optional, `-?` none.
            optional: Option<bool>,
        },
        /// `x is T`. The name is empty for `this`. For `asserts x`, the type can be missing.
        Predicate { name: Name, ty: u32, asserts: bool },
        /// `this` in a class or interface.
        This(u32),
        /// Template literal type with substitutions.
        Template,
        /// Name potentially declared in a parse gap.
        Lost,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub(crate) enum Expr {
        /// Name potentially declared in a parse gap.
        Lost,
        /// Expression with an unknown or unused type.
        Unknown,
        Keyword(Keyword),
        Text(Name),
        Number(Name),
        /// Binding with flow facts at the use site.
        Name { binding: Binding, flow: u32 },
        /// `this` in a class, object or function.
        This { owner: u32, flow: u32 },
        /// `super` in a class.
        Super(u32),
        /// `is_chain` includes `?.` on the receiver as well as the member.
        Member { object: u32, name: Name, flow: u32, is_chain: bool },
        /// `object[index]`.
        Element { object: u32, index: u32, flow: u32 },
        /// `context` supplies the expected type. `is_chain` marks optional calls.
        Call {
            callee: u32,
            arguments: Box<[u32]>,
            type_arguments: Box<[u32]>,
            context: u32,
            is_chain: bool,
            /// Module load, such as `require("./a")`.
            is_loading: bool,
        },
        New { callee: u32, arguments: Box<[u32]>, type_arguments: Box<[u32]>, context: u32 },
        /// JSX call with attributes as an object argument.
        Jsx { tag: u32, attributes: u32, type_arguments: Box<[u32]> },
        /// An object, function or class.
        Declared(u32),
        Array { elements: Box<[u32]>, is_const: bool },
        Spread(u32),
        /// Expression with an explicit type, such as `x as T`.
        Typed(u32),
        /// `x satisfies T` and `x as const`.
        Same(u32),
        /// `x!`.
        NonNull(u32),
        /// `f<T>`.
        Instantiated { function: u32, arguments: Box<[u32]> },
        Await(u32),
        Not(u32),
        TypeOf(u32),
        And { left: u32, right: u32 },
        /// `||` and `??`.
        Or { left: u32, right: u32 },
        Choice { condition: u32, yes: u32, no: u32 },
        /// Equality or inequality, strict or loose.
        Equals { left: u32, right: u32, is_not: bool },
        InstanceOf { left: u32, right: u32 },
        In { left: u32, right: u32 },
        Plus { left: u32, right: u32 },
        /// `import("x")`.
        Import(Name),
        /// Parameter value before destructuring.
        Parameter(u32),
        /// `{ name }` of a value in a pattern, with a default or [`NONE`].
        Picked { source: u32, name: Name, default: u32 },
        /// `[, x]` of a value in a pattern, with a default or [`NONE`].
        Indexed { source: u32, index: u32, default: u32 },
        /// Object `...rest` with the keys already extracted.
        Rest { source: u32, names: Box<[Name]> },
        /// `...rest` in a pattern for an array.
        RestElements(u32),
        /// `for ... of` or `for await ... of`.
        Iterated { over: u32, is_async: bool },
    }

    /// Source of contextual types for function, object and array expressions.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub(crate) enum Context {
        Type(u32),
        /// An argument of a call.
        Argument { call: u32, index: u32 },
        /// Union alternatives compatible with the object's properties.
        Object { context: u32, object: u32 },
        /// A property of an object with a context.
        Property { object: u32, name: Name },
        /// An element of an array with a context.
        Element { array: u32, index: u32 },
        /// Function return context.
        Result(u32),
        /// Assignment target.
        Target(u32),
    }

    /// Control-flow evidence for narrowing at a use site.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub(crate) enum Fact {
        Condition { condition: u32, is_true: bool },
        /// Standalone call that may narrow an argument via `asserts x is T`.
        Asserted { call: u32 },
        /// `switch` on the subject with one of the values, or with none of them.
        Case { subject: u32, values: Box<[u32]>, is_one: bool },
        Assigned { target: u32, value: u32 },
        /// Bitmask of names potentially reassigned on incoming paths.
        Join { names: u64 },
        /// If `call` never returns, only `other` reaches the join.
        Ended { call: u32, other: u32 },
        /// The start of a function, which can run later.
        Function,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub(crate) struct Flow {
        pub before: u32,
        pub fact: Fact,
        /// Bitmask of names affected by this fact or any predecessor.
        pub names: u64,
    }

    /// Top-level statement group with unit-local indices.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub(crate) struct Unit {
        pub decls: Vec<Decl>,
        /// Function-valued assignments, parented by the owning declaration. Not
        /// part of `Decl::members`, which holds a function's parameters.
        pub function_properties: Box<[u32]>,
        pub types: Vec<Type>,
        pub exprs: Vec<Expr>,
        pub contexts: Vec<Context>,
        pub flows: Vec<Flow>,
    }

    /// Top-level binding in a module.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum Local {
        /// A declaration in a unit.
        Decl { unit: u32, decl: u32 },
        /// Import by module specifier index and imported name.
        Import { module: u32, name: Imported },
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum Imported {
        Name(Name),
        /// `import * as x`.
        All,
        /// `import x = require("y")`.
        Equals,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum Export {
        /// A name at the top of the module.
        Local(Name),
        /// The value behind `export default` or `export =`.
        Value { unit: u32, decl: u32 },
        /// Re-export from another module.
        From { module: u32, name: Imported },
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum ModuleKind {
        /// Top-level names are local to this module.
        Module,
        /// A file without imports and exports, whose names are visible everywhere.
        Script,
        /// `declare global`.
        Global,
        /// `declare module "x"`, which describes a module or adds to it.
        Ambient,
    }

    /// Source of JSX element types selected by file pragmas.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum Jsx {
        /// No file pragma; use project settings.
        Settings,
        /// `@jsxImportSource`, by the number of the module specifier.
        Module(u32),
        /// `@jsx`, by the first name in it.
        Factory(Name),
    }

    /// Original name behind an alias.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub(crate) enum Own {
        Name(Box<str>),
        /// A default import, by module specifier index.
        Default(u32),
    }

    /// Module bindings, exports and dependencies.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub(crate) struct Names {
        pub kind: ModuleKind,
        /// The name of a [`ModuleKind::Ambient`] module.
        pub name: Box<str>,
        /// Ambient context from a declaration file or a `declare` block.
        pub is_declaration: bool,
        /// A top-level gap may hide declarations or exports.
        pub is_broken: bool,
        /// The texts in imports, exports and `import("x")`.
        pub specifiers: Vec<Box<str>>,
        /// Sorted by name, then source order.
        pub locals: Vec<(Name, Local)>,
        /// Top-level ambient `var` names, unlike block-scoped `let` and `const`.
        pub ambient_vars: Vec<Name>,
        /// Sorted by name.
        pub exports: Vec<(Name, Export)>,
        /// `export * from`, by the number of the module specifier.
        pub stars: Vec<u32>,
        /// Export aliases paired with original names. Default exports use
        /// [`module_name`](crate::config::module_name) as the alias.
        pub renamed: Vec<(Name, Own)>,
        /// `templateUrl` paths normalized by [`template_name`](crate::config::template_name).
        pub templates: Vec<Name>,
        /// `export as namespace x`.
        pub global_name: Option<Name>,
        pub jsx: Jsx,
    }
}

impl Decl {
    pub(crate) fn new(kind: DeclKind, flags: u32, name: Name, parent: u32) -> Self {
        Self {
            kind,
            flags,
            name,
            parent,
            next: NONE,
            first: NONE,
            type_parameters: Box::default(),
            members: Box::default(),
            ty: NONE,
            default_type: NONE,
            value: NONE,
            base_arguments: Box::default(),
            bases: Box::default(),
            results: Box::default(),
            yields: Box::default(),
            context: NONE,
        }
    }

    pub(crate) fn has(&self, flag: u32) -> bool {
        self.flags & flag != 0
    }

    /// A single implementation, not a signature, overload group or function expression.
    pub(crate) fn is_stable_function(&self) -> bool {
        self.kind == DeclKind::Function
            && self.has(flags::NAMED)
            && self.has(flags::HAS_BODY)
            && self.first == NONE
            && self.next == NONE
            && !self.has(
                flags::EXPRESSION
                    | flags::AMBIENT
                    | flags::GENERATOR
                    | flags::BROKEN
                    | flags::REASSIGNED
                    | flags::DYNAMIC_FUNCTION,
            )
    }
}

impl Default for Unit {
    /// Reserve index zero for `NONE` in each table.
    fn default() -> Self {
        Self {
            decls: vec![Decl::new(DeclKind::Nothing, 0, WORDS.empty, NONE)],
            function_properties: Box::default(),
            types: vec![Type::Keyword(Keyword::Unknown)],
            exprs: vec![Expr::Unknown],
            contexts: vec![Context::Type(NONE)],
            flows: vec![Flow {
                before: NONE,
                fact: Fact::Function,
                names: 0,
            }],
        }
    }
}

/// A shared bit in [`Flow::names`]. A clear bit rules out a name, but a set bit
/// cannot identify a binding because different names can hash to the same bit.
pub(crate) fn name_bit(name: Name) -> u64 {
    use std::hash::BuildHasher;

    1 << (rustc_hash::FxBuildHasher.hash_one(name) >> 58)
}

impl Names {
    pub(crate) fn new(kind: ModuleKind, name: &str) -> Self {
        Self {
            kind,
            name: name.into(),
            is_declaration: false,
            is_broken: false,
            specifiers: Vec::new(),
            locals: Vec::new(),
            ambient_vars: Vec::new(),
            exports: Vec::new(),
            stars: Vec::new(),
            renamed: Vec::new(),
            templates: Vec::new(),
            global_name: None,
            jsx: Jsx::Settings,
        }
    }

    pub(crate) fn locals_of(&self, name: Name) -> &[(Name, Local)] {
        range_of(&self.locals, name)
    }

    pub(crate) fn exports_of(&self, name: Name) -> &[(Name, Export)] {
        range_of(&self.exports, name)
    }
}

/// Requires name order for correct matches. Unsorted stored data may miss entries.
fn range_of<T>(all: &[(Name, T)], name: Name) -> &[(Name, T)] {
    let start = all.partition_point(|(other, _)| *other < name);
    let length = all[start..].partition_point(|(other, _)| *other == name);
    &all[start..start + length]
}

/// Half-open byte range in the original source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Span {
    pub start: u32,
    pub end: u32,
}

impl Span {
    pub(crate) fn range(self) -> std::ops::Range<usize> {
        self.start as usize..self.end as usize
    }
}

/// A definition or reference to resolve at a source span.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mention {
    Declaration(u32),
    /// Label declaration caught by a named `break` or `continue`.
    Jump(u32),
    /// [`Expr::Name`], [`Expr::Member`] or [`Expr::Picked`].
    Value(u32),
    /// A read-only receiver or a name used only for a type query.
    Receiver(u32),
    /// The name in a direct `name()` or `receiver.name()` invocation.
    Callee {
        expr: u32,
        /// Only `make().name()`, not `(saved = make()).name()` which lowers to the same value.
        on_call: bool,
        /// The result of `name()` is assigned to a property or indexed slot.
        is_stored: bool,
    },
    /// `new` can reference both the class and its constructor.
    Constructed(u32),
    /// [`Type::Name`] or [`Type::Qualified`], used as a type or as the namespace of one.
    Type(u32, Meaning),
    /// The text in `T["x"]`.
    Key(u32),
    /// Direct string argument of a method call, by argument context. Not necessarily a key.
    ArgumentKey(u32),
    /// A candidate key in `Pick<T, "x">`, pending resolution of `Pick` itself.
    PickKey {
        pick: u32,
        object: u32,
        name: Name,
    },
    /// Object property by declaration index.
    ObjectKey(u32),
    /// Intrinsic JSX element, not a component.
    Tag(Name),
    /// Module specifier index and imported binding for an import or re-export.
    Imported(u32, Imported),
    /// A name of the module itself in an export.
    Exported(Name),
    /// The text of a module specifier.
    Module(u32),
    /// The text in `declare module "x"`, by the number of the module.
    Block(u32),
    /// The parameter in `x is T`.
    Binding(Binding),
    /// Embedded code, such as an Angular or Vue template.
    Template,
    /// Name in an unparsed region.
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Mentioned {
    pub span: Span,
    pub module: u32,
    pub unit: u32,
    pub what: Mention,
}

/// Module units and their original declaration spellings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Module<'a> {
    pub names: Names,
    pub units: Vec<Unit>,
    /// The names of all declarations of the units, as they are written.
    pub texts: Vec<Vec<&'a str>>,
}

/// Full per-file IR before pruning for cross-file queries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FileIr<'a> {
    pub modules: Vec<Module<'a>>,
    pub mentions: Vec<Mentioned>,
    /// Private `const x = make()` candidates in the main module: unit, declaration.
    pub module_calls: Vec<(u32, u32)>,
    /// Standalone `x = await make()` statements in the main module: unit, target, RHS.
    pub awaited_assignments: Vec<(u32, u32, u32)>,
    /// Externally visible names, including property names.
    pub declared: Vec<Name>,
    /// Names that omitted code could declare.
    pub lost: Vec<Name>,
}
