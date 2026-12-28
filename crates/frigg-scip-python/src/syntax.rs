//! Parse trees of the Python grammar, with node kinds as numbers.
//!
//! The grammar names its nodes with strings. Looking a string up for every node is slow, so the
//! kinds that matter here get an enum value once.

use std::cell::RefCell;
use std::sync::OnceLock;

use frigg_grammar_python::LANGUAGE;
use frigg_syntax::{Node, Parser, Tree};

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
    AliasedImport = "aliased_import",
    ArgumentList = "argument_list",
    AsPattern = "as_pattern",
    AsPatternTarget = "as_pattern_target",
    Assert = "assert_statement",
    Assignment = "assignment",
    Attribute = "attribute",
    AugmentedAssignment = "augmented_assignment",
    Await = "await",
    BinaryOperator = "binary_operator",
    Block = "block",
    BooleanOperator = "boolean_operator",
    Break = "break_statement",
    Call = "call",
    CaseClause = "case_clause",
    CasePattern = "case_pattern",
    Chevron = "chevron",
    ClassDefinition = "class_definition",
    ClassPattern = "class_pattern",
    ComparisonOperator = "comparison_operator",
    ConcatenatedString = "concatenated_string",
    ConditionalExpression = "conditional_expression",
    ConstrainedType = "constrained_type",
    Continue = "continue_statement",
    DecoratedDefinition = "decorated_definition",
    Decorator = "decorator",
    DefaultParameter = "default_parameter",
    Delete = "delete_statement",
    DictPattern = "dict_pattern",
    Dictionary = "dictionary",
    DictionaryComprehension = "dictionary_comprehension",
    DictionarySplat = "dictionary_splat",
    DictionarySplatPattern = "dictionary_splat_pattern",
    DottedName = "dotted_name",
    ElifClause = "elif_clause",
    Ellipsis = "ellipsis",
    ElseClause = "else_clause",
    Error = "ERROR",
    ExceptClause = "except_clause",
    Exec = "exec_statement",
    ExpressionList = "expression_list",
    ExpressionStatement = "expression_statement",
    False = "false",
    FinallyClause = "finally_clause",
    Float = "float",
    ForInClause = "for_in_clause",
    For = "for_statement",
    FormatSpecifier = "format_specifier",
    FunctionDefinition = "function_definition",
    FutureImport = "future_import_statement",
    GeneratorExpression = "generator_expression",
    GenericType = "generic_type",
    Global = "global_statement",
    Identifier = "identifier",
    IfClause = "if_clause",
    If = "if_statement",
    ImportFrom = "import_from_statement",
    ImportPrefix = "import_prefix",
    Import = "import_statement",
    Integer = "integer",
    Interpolation = "interpolation",
    KeywordArgument = "keyword_argument",
    KeywordPattern = "keyword_pattern",
    KeywordSeparator = "keyword_separator",
    Lambda = "lambda",
    LambdaParameters = "lambda_parameters",
    List = "list",
    ListComprehension = "list_comprehension",
    ListPattern = "list_pattern",
    ListSplat = "list_splat",
    ListSplatPattern = "list_splat_pattern",
    Match = "match_statement",
    MemberType = "member_type",
    Module = "module",
    NamedExpression = "named_expression",
    None = "none",
    Nonlocal = "nonlocal_statement",
    NotOperator = "not_operator",
    Pair = "pair",
    Parameters = "parameters",
    Parenthesized = "parenthesized_expression",
    ParenthesizedListSplat = "parenthesized_list_splat",
    PatternList = "pattern_list",
    PositionalSeparator = "positional_separator",
    Print = "print_statement",
    Raise = "raise_statement",
    RelativeImport = "relative_import",
    Return = "return_statement",
    Set = "set",
    SetComprehension = "set_comprehension",
    Slice = "slice",
    SplatPattern = "splat_pattern",
    SplatType = "splat_type",
    String = "string",
    StringContent = "string_content",
    StringStart = "string_start",
    Subscript = "subscript",
    True = "true",
    Try = "try_statement",
    Tuple = "tuple",
    TuplePattern = "tuple_pattern",
    Type = "type",
    TypeAlias = "type_alias_statement",
    TypeParameter = "type_parameter",
    TypedDefaultParameter = "typed_default_parameter",
    TypedParameter = "typed_parameter",
    UnaryOperator = "unary_operator",
    UnionPattern = "union_pattern",
    UnionType = "union_type",
    While = "while_statement",
    WildcardImport = "wildcard_import",
    WithClause = "with_clause",
    WithItem = "with_item",
    With = "with_statement",
    Yield = "yield",
}

/// The kinds by the number that a node has for its kind.
fn kinds() -> &'static [Kind] {
    static KINDS: OnceLock<Vec<Kind>> = OnceLock::new();
    KINDS.get_or_init(|| {
        let tables = LANGUAGE.tables();
        let symbols = tables.symbol_names.iter().zip(&tables.symbol_metadata);
        // Keywords such as `lambda` and `await` share their name with a node.
        let kinds = symbols.map(|(name, metadata)| match metadata.named {
            true => kind_from_name(name),
            false => Kind::Other,
        });
        kinds.collect()
    })
}

/// Shorter ways to look at a node.
pub(crate) trait NodeExt<'t>: Sized {
    fn k(self) -> Kind;
    fn field(self, field: &str) -> Option<Node<'t>>;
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

    fn field(self, field: &str) -> Option<Node<'t>> {
        self.child_by_field_name(field)
    }

    fn parts(self) -> impl Iterator<Item = Node<'t>> {
        self.named_children().filter(|child| !child.is_extra())
    }

    fn part(self, kind: Kind) -> Option<Node<'t>> {
        self.children().find(|child| child.k() == kind)
    }

    fn has_token(self, token: &str) -> bool {
        self.children()
            .any(|child| !child.is_named() && child.kind() == token)
    }
}

pub(crate) fn parse(text: &str) -> Option<Tree> {
    thread_local! {
        static PARSER: RefCell<Parser> = RefCell::new(Parser::new(LANGUAGE.into()));
    }
    PARSER.with_borrow_mut(|parser| parser.parse(text))
}
