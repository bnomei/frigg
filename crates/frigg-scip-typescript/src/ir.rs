//! What a file declares and what its expressions look like, without places in the text.
//!
//! A file is one [`Module`], and every `declare module "x"` and `declare global` in it is another
//! one. A module consists of [`Unit`]s, one for each statement at its top. A unit has its own
//! lists of declarations, types and expressions, which refer to each other by number. These
//! numbers can come from a state that anybody wrote, so whoever follows them has to expect that
//! they lead nowhere or in circles.
//!
//! For its own names a file uses everything in it. Other files see only the part that can matter
//! outside, which [`crate::facts`] keeps. Bodies of functions that say what they return are not in
//! it, so most edits change nothing there.

use std::sync::LazyLock;

use frigg_scip::{Name, stored};

/// Nothing. The first entry of every list stands for it.
pub(crate) const NONE: u32 = 0;

/// Something in a list, or [`NONE`].
pub(crate) fn some(number: u32) -> Option<u32> {
    (number != NONE).then_some(number)
}

macro_rules! words {
    ($($field:ident = $text:literal,)+) => {
        /// Names that mean something to the language or to its library.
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
    module = "module",
    element = "Element",
    empty = "",
    push = "push",
    unshift = "unshift",
    export_equals = "export=",
    error = "Error",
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
    promise = "Promise",
    promise_like = "PromiseLike",
    props = "props",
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
    value = "value",
}

stored! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
    pub(crate) enum DeclKind {
        /// The first entry of a list, which stands for nothing.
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
        /// Of a class, an interface, an object type or an object.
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
    }
}

impl DeclKind {
    /// What a name with this kind of declaration can be used as.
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

    /// Something that other declarations are members of.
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

/// What a name is used as. One name can be a value, a type and a namespace at the same time.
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
    /// A parameter without a type, whose type can come from what is around the function.
    pub(crate) const UNTYPED: u32 = 1 << 9;
    /// It has a name that is known.
    pub(crate) const NAMED: u32 = 1 << 10;
    /// `{ a }`, which means `{ a: a }`.
    pub(crate) const SHORTHAND: u32 = 1 << 11;
    /// The name is computed, so nobody knows it.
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
    /// The names in the pattern of a parameter or variable, which has none itself.
    pub(crate) const PATTERN: u32 = 1 << 20;
    /// Has a body or a value, so it is not only a signature.
    pub(crate) const HAS_BODY: u32 = 1 << 21;
    /// There is a gap in it, so it can have more members or results than those that are known.
    pub(crate) const BROKEN: u32 = 1 << 22;
    /// A member of a class that no other class can have, whatever its name and type are.
    pub(crate) const PRIVATE: u32 = 1 << 23;
    /// A function that can end without returning a value.
    pub(crate) const ENDS: u32 = 1 << 24;
}

stored! {
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub(crate) struct Decl {
        pub kind: DeclKind,
        pub flags: u32,
        /// The name of nothing if there is none, or if it is not known.
        pub name: Name,
        /// The declaration around this one.
        pub parent: u32,
        /// The next declaration in the same block with the same name.
        pub next: u32,
        /// The first of those, if it is another one.
        pub first: u32,
        pub type_parameters: Box<[u32]>,
        /// Members of a class, namespace or object, or parameters of a function.
        pub members: Box<[u32]>,
        /// The type of a variable, the result of a function, what an alias stands for, or what a
        /// type parameter extends.
        pub ty: u32,
        /// The type that a type parameter has if there is no other, or the type of the keys of an
        /// index signature.
        pub default_type: u32,
        /// The value of a variable or property, or the class that a class extends.
        pub value: u32,
        /// Type arguments of the class that a class extends.
        pub base_arguments: Box<[u32]>,
        /// What an interface extends or a class implements.
        pub bases: Box<[u32]>,
        /// What a function returns, or all that a variable without a value gets later.
        pub results: Box<[u32]>,
        /// What a generator yields.
        pub yields: Box<[u32]>,
        /// Where a function or object is, which can tell its types.
        pub context: u32,
    }

    /// A name in the text. It means the declaration `local` of the same unit, or is looked up by
    /// its text in the namespaces around `within` and then in the module.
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

    /// A part of a tuple type.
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
            /// The keys.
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
        /// Text with something in it.
        Template,
        /// A name that broken code could declare.
        Lost,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub(crate) enum Expr {
        /// A name that broken code could declare.
        Lost,
        /// Something whose type does not matter or is not known.
        Unknown,
        Keyword(Keyword),
        Text(Name),
        Number(Name),
        /// A name, and what is known where it is used.
        Name { binding: Binding, flow: u32 },
        /// `this` in a class, object or function.
        This { owner: u32, flow: u32 },
        /// `super` in a class.
        Super(u32),
        /// The flag says that there is a `?.` in it, before the name or before what is in front.
        Member { object: u32, name: Name, flow: u32, is_chain: bool },
        /// `object[index]`.
        Element { object: u32, index: u32, flow: u32 },
        /// The context tells which type is expected. The flag says that `?.` is before the
        /// arguments.
        Call {
            callee: u32,
            arguments: Box<[u32]>,
            type_arguments: Box<[u32]>,
            context: u32,
            is_chain: bool,
            /// It loads a file of the project, such as `require("./a")`.
            is_loading: bool,
        },
        New { callee: u32, arguments: Box<[u32]>, type_arguments: Box<[u32]>, context: u32 },
        /// An element with its attributes, which are an object. It works like a call.
        Jsx { tag: u32, attributes: u32, type_arguments: Box<[u32]> },
        /// An object, function or class.
        Declared(u32),
        Array { elements: Box<[u32]>, is_const: bool },
        Spread(u32),
        /// `x as T`, and a value that has an own type for another reason.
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
        /// `===` and the like, or `!==`.
        Equals { left: u32, right: u32, is_not: bool },
        InstanceOf { left: u32, right: u32 },
        In { left: u32, right: u32 },
        Plus { left: u32, right: u32 },
        /// `import("x")`.
        Import(Name),
        /// The value of a parameter before its pattern takes it apart.
        Parameter(u32),
        /// `{ name }` of a value in a pattern, with a default or [`NONE`].
        Picked { source: u32, name: Name, default: u32 },
        /// `[, x]` of a value in a pattern, with a default or [`NONE`].
        Indexed { source: u32, index: u32, default: u32 },
        /// `...rest` in a pattern for an object. The names are those that are taken before.
        Rest { source: u32, names: Box<[Name]> },
        /// `...rest` in a pattern for an array.
        RestElements(u32),
        /// What a loop goes over. The flag says `for await`.
        Iterated { over: u32, is_async: bool },
    }

    /// Where a function, object or array is, because this can say what types its parts have.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub(crate) enum Context {
        Type(u32),
        /// An argument of a call.
        Argument { call: u32, index: u32 },
        /// The parts of a union that an object can be, going by its own properties.
        Object { context: u32, object: u32 },
        /// A property of an object with a context.
        Property { object: u32, name: Name },
        /// An element of an array with a context.
        Element { array: u32, index: u32 },
        /// What a function returns.
        Result(u32),
        /// Assigned to something.
        Target(u32),
    }

    /// Something that is known at a place because of what ran before it.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub(crate) enum Fact {
        /// An expression was true, or false.
        Condition { condition: u32, is_true: bool },
        /// A statement that is only a call, which can say `asserts x is T`.
        Asserted { call: u32 },
        /// `switch` on the subject with one of the values, or with none of them.
        Case { subject: u32, values: Box<[u32]>, is_one: bool },
        Assigned { target: u32, value: u32 },
        /// Several ways lead here, and some of them change these names, given by their bits.
        Join { names: u64 },
        /// Two ways lead here, and one ends with a call. If that never returns, only the other way
        /// leads here.
        Ended { call: u32, other: u32 },
        /// The start of a function, which can run later.
        Function,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub(crate) struct Flow {
        pub before: u32,
        pub fact: Fact,
        /// A bit for every name that this and all facts before it are about.
        pub names: u64,
    }

    /// One statement at the top of a module.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub(crate) struct Unit {
        pub decls: Vec<Decl>,
        pub types: Vec<Type>,
        pub exprs: Vec<Expr>,
        pub contexts: Vec<Context>,
        pub flows: Vec<Flow>,
    }

    /// What a name at the top of a module stands for.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum Local {
        /// A declaration in a unit.
        Decl { unit: u32, decl: u32 },
        /// Something that an import brings, by the number of its module specifier.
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
        /// Something from another module.
        From { module: u32, name: Imported },
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum ModuleKind {
        /// Its top names are only visible in it.
        Module,
        /// A file without imports and exports, whose names are visible everywhere.
        Script,
        /// `declare global`.
        Global,
        /// `declare module "x"`, which describes a module or adds to it.
        Ambient,
    }

    /// Where the types of JSX elements come from, as a comment in the file says it.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum Jsx {
        /// Nothing says it, so the settings of the project do.
        Settings,
        /// `@jsxImportSource`, by the number of the module specifier.
        Module(u32),
        /// `@jsx`, by the first name in it.
        Factory(Name),
    }

    /// What something is called that others know by another name.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub(crate) enum Own {
        Name(Box<str>),
        /// It is what another module exports by default, by the number of the module specifier.
        Default(u32),
    }

    /// Names that lead somewhere, and what a file or block exports.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub(crate) struct Names {
        pub kind: ModuleKind,
        /// The name of a [`ModuleKind::Ambient`] module.
        pub name: Box<str>,
        /// Whether the file only declares things that exist elsewhere.
        pub is_declaration: bool,
        /// There is a gap at its top, so it can declare and export more.
        pub is_broken: bool,
        /// The texts in imports, exports and `import("x")`.
        pub specifiers: Vec<Box<str>>,
        /// Sorted by name, and by place within one name.
        pub locals: Vec<(Name, Local)>,
        /// Sorted by name.
        pub exports: Vec<(Name, Export)>,
        /// `export * from`, by the number of the module specifier.
        pub stars: Vec<u32>,
        /// Names by which others can know something that has another one here. What a module exports
        /// by default is known by [`module_name`](crate::config::module_name).
        pub renamed: Vec<(Name, Own)>,
        /// Files that `templateUrl` names, as [`template_name`](crate::config::template_name) says.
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
}

impl Default for Unit {
    /// A unit in which only the entries that stand for nothing exist.
    fn default() -> Self {
        Self {
            decls: vec![Decl::new(DeclKind::Nothing, 0, WORDS.empty, NONE)],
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

/// The bit of a name in [`Flow::names`].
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

/// Nothing is found if a forged state has another order.
fn range_of<T>(all: &[(Name, T)], name: Name) -> &[(Name, T)] {
    let start = all.partition_point(|(other, _)| *other < name);
    let length = all[start..].partition_point(|(other, _)| *other == name);
    &all[start..start + length]
}

/// Bytes in the text.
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

/// A place in the text that names something.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mention {
    Declaration(u32),
    /// [`Expr::Name`], [`Expr::Member`] or [`Expr::Picked`].
    Value(u32),
    /// The name of a class behind `new`, which also means the constructor.
    Constructed(u32),
    /// [`Type::Name`] or [`Type::Qualified`], used as a type or as the namespace of one.
    Type(u32, Meaning),
    /// The text in `T["x"]`.
    Key(u32),
    /// The name of a property of an object, by its declaration.
    ObjectKey(u32),
    /// The name of an element that is not a component.
    Tag(Name),
    /// A name in an import or export: the number of the specifier and what is taken from it.
    Imported(u32, Imported),
    /// A name of the module itself in an export.
    Exported(Name),
    /// The text of a module specifier.
    Module(u32),
    /// The text in `declare module "x"`, by the number of the module.
    Block(u32),
    /// The parameter in `x is T`.
    Binding(Binding),
    /// Text with code in another language, such as a template of Angular or Vue.
    Template,
    /// A name in code that could not be read.
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Mentioned {
    pub span: Span,
    pub module: u32,
    pub unit: u32,
    pub what: Mention,
}

/// A module with all of its units.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Module<'a> {
    pub names: Names,
    pub units: Vec<Unit>,
    /// The names of all declarations of the units, as they are written.
    pub texts: Vec<Vec<&'a str>>,
}

/// A file with everything in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FileIr<'a> {
    pub modules: Vec<Module<'a>>,
    pub mentions: Vec<Mentioned>,
    /// Names of properties and everything else that can be named from elsewhere.
    pub declared: Vec<Name>,
    /// Names in code that was not read, which can declare all of them.
    pub lost: Vec<Name>,
}
