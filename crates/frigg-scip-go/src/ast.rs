//! Go syntax retained for name resolution. Types share expression nodes because declarations
//! disambiguate indexing, instantiation, dereferencing and qualified names. Stored declarations
//! omit source offsets and function bodies, which cannot affect other files.

use frigg_scip::stored;

use crate::names::Name;

stored! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct Ident {
        pub(crate) name: Name,
        pub(crate) at: u32,
    }

    /// Declaration identifier with spelling retained for symbol generation.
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
        /// Bitwise OR or a union of constraint terms.
        Union,
        Other,
    }

    /// Flat operation chains prevent long selector and call sequences from consuming stack depth.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Expr {
        pub(crate) first: First,
        pub(crate) after: Vec<After>,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum First {
        /// Invalid syntax or exhausted nesting budget.
        Unknown,
        Ident(Ident),
        /// `u64::MAX` for integers not evaluated by the parser.
        Int(u64),
        Literal(Literal),
        Star(Box<Expr>),
        Unary { operator: Unary, inner: Box<Expr> },
        Paren(Box<Expr>),
        Function(Box<Function>),
        /// Nested literal with an implicit element type.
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
        /// A missing delimiter may change the selector's receiver.
        Unsettled(Ident),
        /// Indexing and generic instantiation share this syntax.
        Index(Vec<Expr>),
        Slice(Vec<Expr>),
        /// A spread call passes the final slice as the variadic argument list.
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

    /// Parameters or results grouped by type. Unnamed entries retain a placeholder identifier.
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
        /// Embedded field names come from the unqualified type name.
        pub(crate) names: Vec<Named>,
        pub(crate) ty: Expr,
        pub(crate) is_embedded: bool,
        /// Tags affect struct identity, but their contents are not stored.
        pub(crate) has_tag: bool,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Struct {
        pub(crate) fields: Vec<Fields>,
        /// False if parsing could have missed fields.
        pub(crate) is_whole: bool,
        /// Index among the declaration's externally visible type literals.
        pub(crate) literal: Option<u32>,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Interface {
        pub(crate) methods: Vec<Method>,
        pub(crate) elements: Vec<Expr>,
        /// False if parsing could have missed methods or constraints.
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
        /// An empty right side may indicate an unfinished short declaration.
        Assign { left: Vec<Expr>, right: Vec<Expr> },
        Define { left: Vec<Expr>, right: Vec<Expr> },
        Decl(Box<Decl>),
        Return(Vec<Expr>),
        /// The labeled statement follows as a separate node.
        Label(Ident),
        Jump(Ident),
        Block(Block),
        If(Box<If>),
        Switch(Box<Switch>),
        TypeSwitch(Box<TypeSwitch>),
        Select(Vec<Clause>),
        For(Box<For>),
        Range(Box<Range>),
        /// Possible bindings introduced by an incomplete statement.
        Unclear(Vec<Name>),
        /// Earlier bindings whose block boundaries are uncertain.
        Lost(Vec<Name>),
    }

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
        /// Potential declarations in skipped text.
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
        // Box optional function data to limit the size of every stored declaration.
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
            /// Reuses the preceding constant's type and initializer.
            repeats: bool,
        },
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Decl {
        pub(crate) names: Vec<Named>,
        pub(crate) data: DeclData,
        /// Exceeds the shared declaration budget for per-name inference.
        pub(crate) is_long: bool,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum ImportKind {
        /// Uses the declared package name, not the final path component.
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
        /// Byte offset inside the opening quote.
        pub(crate) at: u32,
        pub(crate) kind: ImportKind,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct File {
        pub(crate) package: Option<Named>,
        /// Header constraint before applying filename tags.
        pub(crate) constraint: Box<str>,
        pub(crate) imports: Vec<Import>,
        pub(crate) decls: Vec<Decl>,
        /// False if a top-level parse error could hide declarations.
        pub(crate) is_whole: bool,
        /// Includes fields and methods in the declaration budget.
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
    pub(crate) fn as_ident(&self) -> Option<Ident> {
        match (&self.first, &self.after[..]) {
            (First::Ident(ident), []) => Some(*ident),
            _ => None,
        }
    }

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

pub(crate) fn count(params: &[Params]) -> usize {
    params.iter().map(|params| params.names.len()).sum()
}

pub(crate) fn each(params: &[Params]) -> impl Iterator<Item = (Ident, &Expr)> {
    params
        .iter()
        .flat_map(|params| params.names.iter().map(|name| (*name, &params.ty)))
}
