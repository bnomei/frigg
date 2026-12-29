//! Parse trees of the Nim grammar, with node kinds as numbers, and how Nim compares names.

use std::borrow::Cow;
use std::cell::RefCell;
use std::ops::Range;
use std::sync::OnceLock;

use frigg_grammar_nim::LANGUAGE;
use frigg_syntax::{Node, Parser, Tree};

macro_rules! node_kinds {
    ($($kind:ident = $name:literal,)+) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub(crate) enum Kind { Other, Token, Error, $($kind,)+ }

        fn kind_from_name(name: &str) -> Kind {
            match name { $($name => Kind::$kind,)+ _ => Kind::Other }
        }
    };
}

node_kinds! {
    Quoted = "accent_quoted",
    Arguments = "argument_list",
    Array = "array_construction",
    Assignment = "assignment",
    Bind = "bind_statement",
    Blank = "blank_identifier",
    Block = "block",
    BlockComment = "block_comment",
    BlockDocs = "block_documentation_comment",
    Bracket = "bracket_expression",
    Break = "break_statement",
    Call = "call",
    Case = "case",
    Cast = "cast",
    Char = "char_literal",
    Colon = "colon_expression",
    Comment = "comment",
    Concept = "concept_declaration",
    Conditional = "conditional_declaration",
    Const = "const_section",
    Continue = "continue_statement",
    Converter = "converter_declaration",
    CurlySet = "curly_construction",
    Curly = "curly_expression",
    Distinct = "distinct_type",
    Do = "do_block",
    Docs = "documentation_comment",
    Dot = "dot_expression",
    DotGeneric = "dot_generic_call",
    ElifBranch = "elif_branch",
    ElseBranch = "else_branch",
    Enum = "enum_declaration",
    EnumField = "enum_field_declaration",
    EnumType = "enum_type",
    Equal = "equal_expression",
    ExceptBranch = "except_branch",
    ExceptClause = "except_clause",
    Export = "export_statement",
    Exported = "exported_symbol",
    List = "expression_list",
    Field = "field_declaration",
    Fields = "field_declaration_list",
    FinallyBranch = "finally_branch",
    Float = "float_literal",
    For = "for",
    Func = "func_declaration",
    FuncValue = "func_expression",
    CodedString = "generalized_string",
    Generics = "generic_parameter_list",
    Identifier = "identifier",
    If = "if",
    ImportFrom = "import_from_statement",
    Import = "import_statement",
    Include = "include_statement",
    Infix = "infix_expression",
    Integer = "integer_literal",
    String = "interpreted_string_literal",
    Iterator = "iterator_declaration",
    IteratorValue = "iterator_expression",
    IteratorType = "iterator_type",
    Let = "let_section",
    LongString = "long_string_literal",
    Macro = "macro_declaration",
    Method = "method_declaration",
    Mixin = "mixin_statement",
    Nil = "nil_literal",
    Object = "object_declaration",
    ObjectType = "object_type",
    OfBranch = "of_branch",
    Operator = "operator",
    Parameter = "parameter_declaration",
    Parameters = "parameter_declaration_list",
    Parenthesized = "parenthesized",
    PointerType = "pointer_type",
    PragmaExpression = "pragma_expression",
    Pragmas = "pragma_list",
    PragmaStatement = "pragma_statement",
    Prefix = "prefix_expression",
    Proc = "proc_declaration",
    ProcValue = "proc_expression",
    ProcType = "proc_type",
    RawString = "raw_string_literal",
    RefType = "ref_type",
    Return = "return_statement",
    Source = "source_file",
    Statements = "statement_list",
    Static = "static_statement",
    StringContent = "string_content",
    Symbol = "symbol_declaration",
    Symbols = "symbol_declaration_list",
    Template = "template_declaration",
    Try = "try",
    Tuple = "tuple_construction",
    TuplePattern = "tuple_deconstruct_declaration",
    TupleType = "tuple_type",
    TypeDeclaration = "type_declaration",
    TypeExpression = "type_expression",
    TypeSection = "type_section",
    TypeSymbol = "type_symbol_declaration",
    TypeOf = "typeof",
    Using = "using_section",
    Var = "var_section",
    VarType = "var_type",
    Variable = "variable_declaration",
    Variant = "variant_declaration",
    Discriminator = "variant_discriminator_declaration",
    Defer = "defer",
    When = "when",
    While = "while",
    Yield = "yield_statement",
}

/// The kinds by the number that a node has for its kind.
fn kinds() -> &'static [Kind] {
    static KINDS: OnceLock<Vec<Kind>> = OnceLock::new();
    KINDS.get_or_init(|| {
        let tables = LANGUAGE.tables();
        let symbols = tables.symbol_names.iter().zip(&tables.symbol_metadata);
        let kinds = symbols.map(|(name, metadata)| match metadata.named {
            true => kind_from_name(name),
            false => Kind::Token,
        });
        kinds.collect()
    })
}

/// Shorter ways to look at a node.
pub(crate) trait NodeExt<'t>: Copy {
    fn k(self) -> Kind;
    fn text(self, source: &str) -> &str;
    /// Named children without comments.
    fn parts(self) -> impl Iterator<Item = Node<'t>>;
    /// The first child of this kind.
    fn part(self, kind: Kind) -> Option<Node<'t>>;
    fn field(self, name: &str) -> Option<Node<'t>>;
    /// Whether it is one name, with or without backticks.
    fn is_name(self) -> bool;
    /// The place of a name without its backticks.
    fn name_range(self) -> Range<usize>;
}

impl<'t> NodeExt<'t> for Node<'t> {
    fn k(self) -> Kind {
        if self.is_error() {
            return Kind::Error;
        }
        let kind = kinds().get(usize::from(self.kind_id()));
        kind.copied().unwrap_or(Kind::Other)
    }

    fn text(self, source: &str) -> &str {
        source.get(self.byte_range()).unwrap_or("")
    }

    fn parts(self) -> impl Iterator<Item = Node<'t>> {
        self.named_children().filter(|child| {
            !matches!(
                child.k(),
                Kind::Comment | Kind::Docs | Kind::BlockComment | Kind::BlockDocs
            )
        })
    }

    fn part(self, kind: Kind) -> Option<Node<'t>> {
        self.children().find(|child| child.k() == kind)
    }

    fn field(self, name: &str) -> Option<Node<'t>> {
        self.child_by_field_name(name)
    }

    fn is_name(self) -> bool {
        matches!(self.k(), Kind::Identifier | Kind::Quoted)
    }

    fn name_range(self) -> Range<usize> {
        let range = self.byte_range();
        match self.k() {
            Kind::Quoted if range.len() > 2 => range.start + 1..range.end - 1,
            _ => range,
        }
    }
}

pub(crate) fn parse(text: &str) -> Option<Tree> {
    thread_local! {
        static PARSER: RefCell<Parser> = RefCell::new(Parser::new(LANGUAGE.into()));
    }
    let tree = PARSER.with_borrow_mut(|parser| parser.parse(text))?;
    (!tree.parser_gave_up()).then_some(tree)
}

/// A name as Nim compares it: the case counts only for the first letter, and underscores do not
/// count at all. The parts of a name in backticks belong together.
pub(crate) fn normalized(written: &str) -> Cow<'_, str> {
    let is_plain = |(at, sign): (usize, char)| {
        !matches!(sign, '_' | '`' | ' ') && (at == 0 || !sign.is_ascii_uppercase())
    };
    if written.char_indices().all(is_plain) {
        return Cow::Borrowed(written);
    }
    let mut out = String::with_capacity(written.len());
    for sign in written.chars() {
        match sign {
            '`' => {}
            _ if sign.is_whitespace() => {}
            '_' if !out.is_empty() => {}
            _ if out.is_empty() => out.push(sign),
            _ => out.push(sign.to_ascii_lowercase()),
        }
    }
    Cow::Owned(out)
}
