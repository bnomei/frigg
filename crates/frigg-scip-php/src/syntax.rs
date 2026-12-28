//! Parse trees of the PHP grammar, with node kinds and fields as numbers.
//!
//! The grammar names its nodes with strings. Looking a string up for every node is slow, so the
//! kinds that matter here get an enum value once.

use std::cell::RefCell;
use std::sync::OnceLock;

use frigg_grammar_php::LANGUAGE;
use frigg_syntax::{Node, Parser, Tree};

/// A range of bytes in a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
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
    AbstractModifier = "abstract_modifier",
    AnonymousClass = "anonymous_class",
    AnonymousFunction = "anonymous_function",
    AnonymousFunctionUse = "anonymous_function_use_clause",
    Argument = "argument",
    Arguments = "arguments",
    ArrayCreation = "array_creation_expression",
    ArrayElement = "array_element_initializer",
    ArrowFunction = "arrow_function",
    ArgumentPlaceholder = "argument_placeholder",
    Assignment = "assignment_expression",
    Attribute = "attribute",
    AttributeList = "attribute_list",
    AugmentedAssignment = "augmented_assignment_expression",
    BaseClause = "base_clause",
    Binary = "binary_expression",
    Boolean = "boolean",
    BottomType = "bottom_type",
    Break = "break_statement",
    ByRef = "by_ref",
    Case = "case_statement",
    Cast = "cast_expression",
    CastType = "cast_type",
    Catch = "catch_clause",
    ClassConstant = "class_constant_access_expression",
    ClassDeclaration = "class_declaration",
    Clone = "clone_expression",
    ColonBlock = "colon_block",
    Comment = "comment",
    Compound = "compound_statement",
    Conditional = "conditional_expression",
    ConstDeclaration = "const_declaration",
    ConstElement = "const_element",
    Continue = "continue_statement",
    DeclarationList = "declaration_list",
    Declare = "declare_statement",
    DeclareDirective = "declare_directive",
    Default = "default_statement",
    Do = "do_statement",
    DynamicVariable = "dynamic_variable_name",
    Else = "else_clause",
    ElseIf = "else_if_clause",
    Encapsed = "encapsed_string",
    EnumCase = "enum_case",
    EnumDeclaration = "enum_declaration",
    EnumDeclarationList = "enum_declaration_list",
    Error = "ERROR",
    Exit = "exit_statement",
    ExpressionStatement = "expression_statement",
    Finally = "finally_clause",
    Float = "float",
    For = "for_statement",
    Foreach = "foreach_statement",
    FormalParameters = "formal_parameters",
    FunctionCall = "function_call_expression",
    FunctionDefinition = "function_definition",
    FunctionStatic = "function_static_declaration",
    Global = "global_declaration",
    Goto = "goto_statement",
    Heredoc = "heredoc",
    If = "if_statement",
    Include = "include_expression",
    IncludeOnce = "include_once_expression",
    Integer = "integer",
    InterfaceClause = "class_interface_clause",
    InterfaceDeclaration = "interface_declaration",
    IntersectionType = "intersection_type",
    ListLiteral = "list_literal",
    Match = "match_expression",
    MatchArm = "match_conditional_expression",
    MatchConditions = "match_condition_list",
    MatchDefault = "match_default_expression",
    MemberAccess = "member_access_expression",
    MemberCall = "member_call_expression",
    MethodDeclaration = "method_declaration",
    Name = "name",
    NamedLabel = "named_label_statement",
    NamedType = "named_type",
    NamespaceDefinition = "namespace_definition",
    NamespaceName = "namespace_name",
    NamespaceUse = "namespace_use_declaration",
    NamespaceUseClause = "namespace_use_clause",
    NamespaceUseGroup = "namespace_use_group",
    New = "object_creation_expression",
    Nowdoc = "nowdoc",
    Null = "null",
    NullsafeMemberAccess = "nullsafe_member_access_expression",
    NullsafeMemberCall = "nullsafe_member_call_expression",
    OptionalType = "optional_type",
    Pair = "pair",
    Parenthesized = "parenthesized_expression",
    PrimitiveType = "primitive_type",
    PropertyDeclaration = "property_declaration",
    PropertyElement = "property_element",
    PropertyHook = "property_hook",
    PropertyHookList = "property_hook_list",
    PropertyPromotion = "property_promotion_parameter",
    QualifiedName = "qualified_name",
    ReferenceAssignment = "reference_assignment_expression",
    ReferenceModifier = "reference_modifier",
    RelativeName = "relative_name",
    RelativeScope = "relative_scope",
    Require = "require_expression",
    RequireOnce = "require_once_expression",
    Return = "return_statement",
    ScopedCall = "scoped_call_expression",
    ScopedProperty = "scoped_property_access_expression",
    Sequence = "sequence_expression",
    SimpleParameter = "simple_parameter",
    Statements = "program",
    StaticModifier = "static_modifier",
    StaticVariable = "static_variable_declaration",
    String = "string",
    StringContent = "string_content",
    Subscript = "subscript_expression",
    Suppression = "error_suppression_expression",
    Switch = "switch_statement",
    SwitchBlock = "switch_block",
    Throw = "throw_expression",
    TraitDeclaration = "trait_declaration",
    Try = "try_statement",
    TypeList = "type_list",
    Unary = "unary_op_expression",
    UnionType = "union_type",
    Unset = "unset_statement",
    Update = "update_expression",
    UseAs = "use_as_clause",
    UseDeclaration = "use_declaration",
    UseInsteadOf = "use_instead_of_clause",
    UseList = "use_list",
    VariableName = "variable_name",
    VariadicParameter = "variadic_parameter",
    VariadicPlaceholder = "variadic_placeholder",
    VariadicUnpacking = "variadic_unpacking",
    VisibilityModifier = "visibility_modifier",
    While = "while_statement",
    Yield = "yield_expression",
}

/// The kinds by the number that a node has for its kind.
fn kinds() -> &'static [Kind] {
    static KINDS: OnceLock<Vec<Kind>> = OnceLock::new();
    KINDS.get_or_init(|| {
        let tables = LANGUAGE.tables();
        let symbols = tables.symbol_names.iter().zip(&tables.symbol_metadata);
        let kinds = symbols.map(|(name, metadata)| {
            // The keyword `static` has the name of a kind too, but keywords are not named.
            if metadata.named {
                kind_from_name(name)
            } else {
                Kind::Other
            }
        });
        kinds.collect()
    })
}

/// Whether something declares a class or a function with a name.
pub(crate) fn is_declaration(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::ClassDeclaration
            | Kind::InterfaceDeclaration
            | Kind::TraitDeclaration
            | Kind::EnumDeclaration
            | Kind::FunctionDefinition
    )
}

/// Shorter ways to look at a node.
pub(crate) trait NodeExt<'t>: Sized {
    fn k(self) -> Kind;
    fn field(self, field: &str) -> Option<Node<'t>>;
    fn text(self, source: &str) -> &str;
    fn place(self) -> Span;
    /// Named children without comments.
    fn parts(self) -> Vec<Node<'t>>;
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

    fn text(self, source: &str) -> &str {
        source.get(self.byte_range()).unwrap_or("")
    }

    fn place(self) -> Span {
        Span {
            start: self.start_byte() as u32,
            end: self.end_byte() as u32,
        }
    }

    fn parts(self) -> Vec<Node<'t>> {
        self.named_children()
            .filter(|child| !child.is_extra())
            .collect()
    }

    fn part(self, kind: Kind) -> Option<Node<'t>> {
        self.children().find(|child| child.k() == kind)
    }

    fn has_token(self, token: &str) -> bool {
        self.children()
            .any(|child| !child.is_named() && child.kind() == token)
    }
}

/// Parses a file. Returns `None` if that takes too much time or memory.
pub(crate) fn parse(text: &str) -> Option<Tree> {
    thread_local! {
        static PARSER: RefCell<Parser> = RefCell::new(Parser::new(LANGUAGE.into()));
    }
    let tree = PARSER.with_borrow_mut(|parser| parser.parse(text));
    tree.filter(|tree| !tree.parser_gave_up())
}
