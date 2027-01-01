//! Lua grammar IDs, source spans and syntax traversal for lowering.

use std::cell::RefCell;
use std::sync::OnceLock;

use frigg_grammar_lua::LANGUAGE;
use frigg_syntax::{Node, Parser, Tree};

/// Byte offsets in the original Lua source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub(crate) struct Span {
    pub start: u32,
    pub end: u32,
}

macro_rules! node_kinds {
    ($($kind:ident = $name:literal,)+) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub(crate) enum Kind { Other, $($kind,)+ }

        fn kind_from_name(name: &str) -> Kind {
            match name { $($name => Kind::$kind,)+ _ => Kind::Other }
        }
    };
}

node_kinds! {
    Arguments = "arguments",
    Assignment = "assignment_statement",
    Attribute = "attribute",
    Binary = "binary_expression",
    Block = "block",
    BracketIndex = "bracket_index_expression",
    Call = "function_call",
    Comment = "comment",
    Do = "do_statement",
    DotIndex = "dot_index_expression",
    Else = "else_statement",
    ElseIf = "elseif_statement",
    Error = "ERROR",
    ExpressionList = "expression_list",
    False = "false",
    Field = "field",
    For = "for_statement",
    ForGeneric = "for_generic_clause",
    ForNumeric = "for_numeric_clause",
    FunctionDeclaration = "function_declaration",
    FunctionDefinition = "function_definition",
    Goto = "goto_statement",
    Identifier = "identifier",
    If = "if_statement",
    ImplicitDeclaration = "implicit_variable_declaration",
    Label = "label_statement",
    MethodIndex = "method_index_expression",
    Nil = "nil",
    Number = "number",
    Parameters = "parameters",
    Parenthesized = "parenthesized_expression",
    Repeat = "repeat_statement",
    Return = "return_statement",
    String = "string",
    StringContent = "string_content",
    Table = "table_constructor",
    True = "true",
    Unary = "unary_expression",
    Vararg = "vararg_expression",
    VariableDeclaration = "variable_declaration",
    VariableList = "variable_list",
    While = "while_statement",
}

/// Cached translation from grammar IDs to the node kinds used during lowering.
fn kinds() -> &'static [Kind] {
    static KINDS: OnceLock<Vec<Kind>> = OnceLock::new();
    KINDS.get_or_init(|| {
        let tables = LANGUAGE.tables();
        let symbols = tables.symbol_names.iter().zip(&tables.symbol_metadata);
        let kinds = symbols.map(|(name, metadata)| {
            if metadata.named {
                kind_from_name(name)
            } else {
                Kind::Other
            }
        });
        kinds.collect()
    })
}

pub(crate) trait NodeExt<'t>: Sized {
    fn k(self) -> Kind;
    fn text(self, source: &str) -> &str;
    fn place(self) -> Span;
    /// Named children without comments.
    fn parts(self) -> impl Iterator<Item = Node<'t>>;
    /// The first child of this kind.
    fn part(self, kind: Kind) -> Option<Node<'t>>;
    /// Whether a keyword or punctuation is a direct child.
    fn has_token(self, token: &str) -> bool;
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

    fn place(self) -> Span {
        Span {
            start: self.start_byte() as u32,
            end: self.end_byte() as u32,
        }
    }

    fn parts(self) -> impl Iterator<Item = Node<'t>> {
        self.named_children()
            .filter(|child| child.k() != Kind::Comment)
    }

    fn part(self, kind: Kind) -> Option<Node<'t>> {
        self.children().find(|child| child.k() == kind)
    }

    fn has_token(self, token: &str) -> bool {
        self.children()
            .any(|child| !child.is_named() && child.kind() == token)
    }
}

/// Keeps recoverable syntax errors for lowering, but rejects an abandoned parse.
pub(crate) fn parse(text: &str) -> Option<Tree> {
    thread_local! {
        static PARSER: RefCell<Parser> = RefCell::new(Parser::new(LANGUAGE.into()));
    }
    let tree = PARSER.with_borrow_mut(|parser| parser.parse(text))?;
    (!tree.parser_gave_up()).then_some(tree)
}
