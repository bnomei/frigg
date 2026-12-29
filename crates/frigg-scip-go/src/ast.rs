//! What a Go file says, without the parts that no name depends on.
//!
//! Types are expressions here, because `a[b]`, `*a` and `a.b` can be either, and only the
//! declarations of the names tell.
//!
//! The declarations of a file are kept for later runs. They have no places and no bodies of
//! functions then, because no other file can notice those.

use frigg_scip::stored;

use crate::names::Name;

stored! {
    /// A name in the file.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct Ident {
        pub(crate) name: Name,
        pub(crate) at: u32,
    }

    /// A name that something is declared under.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Named {
        pub(crate) ident: Ident,
        pub(crate) text: Box<str>,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub enum Direction { Both, Send, Receive }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Literal { Float, Imaginary, Char, Text }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Unary {
        /// `+`, `-` and `^`.
        Number,
        Not,
        Address,
        Receive,
        Tilde,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Binary {
        Compare,
        Logic,
        Shift,
        Add,
        Subtract,
        Multiply,
        /// `|`, also between the types of a constraint.
        Union,
        Other,
    }

    /// An operand and what follows it: `a.b(c) + d` is `a` with a selector, a call and a sum.
    ///
    /// Such a chain can be long, so it must not be nested.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Expr {
        pub(crate) first: First,
        pub(crate) after: Vec<After>,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum First {
        /// Something that is no Go, or that is nested too deeply.
        Unknown,
        Ident(Ident),
        /// `u64::MAX` for numbers that are not written in a simple way.
        Int(u64),
        Literal(Literal),
        Star(Box<Expr>),
        Unary { operator: Unary, inner: Box<Expr> },
        Paren(Box<Expr>),
        Function(Box<Function>),
        /// The elements of a literal inside of another one that has the type.
        Elements(Vec<Element>),

        /// Without a length for `[...]T`.
        Array { length: Option<Box<Expr>>, element: Box<Expr> },
        SliceOf(Box<Expr>),
        Map { key: Box<Expr>, value: Box<Expr> },
        Chan { direction: Direction, element: Box<Expr> },
        FunctionType(Box<Signature>),
        Struct(Box<Struct>),
        Interface(Box<Interface>),
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum After {
        Selector(Ident),
        /// A selector inside of a bracket without an end. It can belong to the bracket.
        Unsettled(Ident),
        /// `a[b]`, or a generic type or function with its arguments.
        Index(Vec<Expr>),
        Slice(Vec<Expr>),
        /// `f(a, b...)` hands over the slice `b` as all other arguments.
        Call { arguments: Vec<Expr>, is_spread: bool },
        /// Without a type for `x.(type)`.
        Assert(Option<Expr>),
        Elements(Vec<Element>),
        Binary { operator: Binary, right: Expr },
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Element {
        pub(crate) key: Option<Expr>,
        pub(crate) value: Expr,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Function {
        pub(crate) signature: Signature,
        pub(crate) body: Option<Block>,
    }

    /// Parameters, results or type parameters that share a type. One without a name has a missing
    /// one.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Params {
        pub(crate) names: Vec<Ident>,
        pub(crate) ty: Expr,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Signature {
        pub(crate) params: Vec<Params>,
        pub(crate) results: Vec<Params>,
        pub(crate) is_variadic: bool,
    }

    /// Fields that share a type.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Fields {
        /// For an embedded field the last part of its type.
        pub(crate) names: Vec<Named>,
        pub(crate) ty: Expr,
        pub(crate) is_embedded: bool,
        /// Whether a text comes after them. It belongs to the struct type.
        pub(crate) has_tag: bool,
    }

    /// `struct { … }`
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Struct {
        pub(crate) fields: Vec<Fields>,
        /// Whether everything in it could be read. Otherwise it can have other fields, too.
        pub(crate) is_whole: bool,
        /// The number among the literals of the declaration that other files can see.
        pub(crate) literal: Option<u32>,
    }

    /// `interface { … }`
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Interface {
        pub(crate) methods: Vec<Method>,
        pub(crate) elements: Vec<Expr>,
        /// Whether everything in it could be read.
        pub(crate) is_whole: bool,
        pub(crate) literal: Option<u32>,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Method {
        pub(crate) name: Named,
        pub(crate) signature: Signature,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum Stmt {
        Expr(Expr),
        Send { channel: Expr, value: Expr },
        /// Without a value if somebody has not finished it. Then it can also be a definition.
        Assign { left: Vec<Expr>, right: Vec<Expr> },
        Define { left: Vec<Expr>, right: Vec<Expr> },
        Decl(Box<Decl>),
        Return(Vec<Expr>),
        /// The statement with the label comes next.
        Label(Ident),
        Jump(Ident),
        Block(Block),
        If(Box<If>),
        Switch(Box<Switch>),
        TypeSwitch(Box<TypeSwitch>),
        Select(Vec<Clause>),
        For(Box<For>),
        Range(Box<Range>),
        /// Names that can be declared from here on, because what declares them is not finished.
        Unclear(Vec<Name>),
        /// Names that statements before this one declare, but maybe in another block.
        Lost(Vec<Name>),
    }

    /// A row of `if … else if … else …`.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct If {
        pub(crate) arms: Vec<Arm>,
        pub(crate) other: Option<Block>,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Arm {
        pub(crate) init: Option<Stmt>,
        pub(crate) condition: Option<Stmt>,
        pub(crate) then: Block,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Switch {
        pub(crate) init: Option<Stmt>,
        pub(crate) tag: Option<Stmt>,
        pub(crate) clauses: Vec<Clause>,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct TypeSwitch {
        pub(crate) init: Option<Stmt>,
        pub(crate) bound: Option<Ident>,
        pub(crate) value: Expr,
        pub(crate) clauses: Vec<Clause>,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct For {
        pub(crate) init: Option<Stmt>,
        pub(crate) condition: Option<Stmt>,
        pub(crate) post: Option<Stmt>,
        pub(crate) body: Block,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Range {
        pub(crate) left: Vec<Expr>,
        pub(crate) is_define: bool,
        pub(crate) over: Expr,
        pub(crate) body: Block,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Block {
        pub(crate) stmts: Vec<Stmt>,
        /// Names in text that could not be read. They can be declarations.
        pub(crate) skipped: Vec<Name>,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Clause {
        pub(crate) values: Vec<Expr>,
        pub(crate) communication: Option<Stmt>,
        pub(crate) body: Block,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Receiver {
        pub(crate) name: Ident,
        /// The type without `*` and type parameters.
        pub(crate) base: Named,
        pub(crate) params: Vec<Ident>,
        pub(crate) is_pointer: bool,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum DeclData {
        // What only some have is in a box. A project keeps the declarations of all files.
        Function {
            receiver: Option<Box<Receiver>>,
            type_params: Vec<Params>,
            signature: Signature,
            body: Option<Box<Block>>,
        },
        Type { params: Vec<Params>, ty: Expr, is_alias: bool },
        Var { ty: Option<Expr>, values: Vec<Expr> },
        Const {
            ty: Option<Expr>,
            values: Vec<Expr>,
            iota: u32,
            /// Whether it has the type and values of one before it.
            repeats: bool,
        },
    }

    /// One declaration, which can declare several names.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Decl {
        pub(crate) names: Vec<Named>,
        pub(crate) data: DeclData,
        /// Whether other files see so much of it that not every one of its names can have all.
        pub(crate) is_long: bool,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum ImportKind {
        /// Under the name that the package gives itself.
        Plain,
        Named(Ident),
        /// `import . "path"`
        Dot,
        /// `import _ "path"`
        Blank,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Import {
        pub(crate) path: Box<str>,
        /// Where the path starts, after the quote.
        pub(crate) at: u32,
        pub(crate) kind: ImportKind,
    }

    /// A whole file.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct File {
        pub(crate) package: Option<Named>,
        /// The build constraint in the comments before the package, as it is written.
        pub(crate) constraint: Box<str>,
        pub(crate) imports: Vec<Import>,
        pub(crate) decls: Vec<Decl>,
        /// Whether everything outside of functions could be read. Otherwise it can declare more.
        pub(crate) is_whole: bool,
        /// How many names it declares, with fields and methods.
        pub(crate) names: u32,
    }
}

impl Ident {
    pub(crate) fn none() -> Self {
        Self {
            name: Name::none(),
            at: 0,
        }
    }
}

impl Stmt {
    /// Whether there are other statements in it that do not belong to a value.
    pub(crate) fn has_block(&self) -> bool {
        !matches!(
            self,
            Self::Expr(_)
                | Self::Send { .. }
                | Self::Assign { .. }
                | Self::Define { .. }
                | Self::Return(_)
        )
    }
}

impl Expr {
    /// The name, if the expression is nothing else.
    pub(crate) fn as_ident(&self) -> Option<Ident> {
        match (&self.first, &self.after[..]) {
            (First::Ident(ident), []) => Some(*ident),
            _ => None,
        }
    }

    /// The expression without parentheses around it.
    pub(crate) fn inner(&self) -> &Self {
        let mut expr = self;
        while let (First::Paren(inner), []) = (&expr.first, &expr.after[..]) {
            expr = inner;
        }
        expr
    }
}

impl From<First> for Expr {
    fn from(first: First) -> Self {
        Self {
            first,
            after: Vec::new(),
        }
    }
}

/// How many names there are.
pub(crate) fn count(params: &[Params]) -> usize {
    params.iter().map(|params| params.names.len()).sum()
}

/// All names with their types.
pub(crate) fn each(params: &[Params]) -> impl Iterator<Item = (Ident, &Expr)> {
    params
        .iter()
        .flat_map(|params| params.names.iter().map(|name| (*name, &params.ty)))
}
