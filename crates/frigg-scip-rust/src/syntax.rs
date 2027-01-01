//! Depth-limited parsing and grammar access for Rust and derived dialects.
//! Deep subtrees become placeholders at the same byte offsets. Their identifiers
//! remain possible declarations and open references in source files.

use std::cell::RefCell;
use std::sync::OnceLock;

use frigg_grammar_rust::LANGUAGE;
use frigg_syntax::{Language, Node, Parser, Tree};

use crate::ast::Span;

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
    AbstractType = "abstract_type",
    Arguments = "arguments",
    ArrayExpression = "array_expression",
    ArrayType = "array_type",
    AssignmentExpression = "assignment_expression",
    AssociatedType = "associated_type",
    AsyncBlock = "async_block",
    Attribute = "attribute",
    AttributeItem = "attribute_item",
    AwaitExpression = "await_expression",
    BaseFieldInitializer = "base_field_initializer",
    BinaryExpression = "binary_expression",
    Block = "block",
    BlockComment = "block_comment",
    BooleanLiteral = "boolean_literal",
    BoundedType = "bounded_type",
    BracketedType = "bracketed_type",
    BreakExpression = "break_expression",
    CallExpression = "call_expression",
    CapturedPattern = "captured_pattern",
    CharLiteral = "char_literal",
    ClosureExpression = "closure_expression",
    ClosureParameters = "closure_parameters",
    CompoundAssignment = "compound_assignment_expr",
    ConstBlock = "const_block",
    ConstItem = "const_item",
    ConstParameter = "const_parameter",
    ContinueExpression = "continue_expression",
    ContractClause = "contract_clause",
    Crate = "crate",
    DeclarationList = "declaration_list",
    DoExpression = "do_expression",
    DynamicType = "dynamic_type",
    ElseClause = "else_clause",
    EmptyStatement = "empty_statement",
    EnumItem = "enum_item",
    EnumVariant = "enum_variant",
    EnumVariantList = "enum_variant_list",
    Error = "ERROR",
    ExpressionStatement = "expression_statement",
    ExternCrate = "extern_crate_declaration",
    ExternModifier = "extern_modifier",
    FieldDeclaration = "field_declaration",
    FieldDeclarationList = "field_declaration_list",
    FieldExpression = "field_expression",
    FieldIdentifier = "field_identifier",
    FieldInitializer = "field_initializer",
    FieldPattern = "field_pattern",
    FloatLiteral = "float_literal",
    ForExpression = "for_expression",
    ForLifetimes = "for_lifetimes",
    ForeignMod = "foreign_mod_item",
    FunctionItem = "function_item",
    FunctionModifiers = "function_modifiers",
    FunctionSignature = "function_signature_item",
    FunctionType = "function_type",
    GenBlock = "gen_block",
    GenericFunction = "generic_function",
    GenericPattern = "generic_pattern",
    GenericType = "generic_type",
    GenericTypeWithTurbofish = "generic_type_with_turbofish",
    HigherRankedBound = "higher_ranked_trait_bound",
    Identifier = "identifier",
    IfExpression = "if_expression",
    ImplItem = "impl_item",
    IndexExpression = "index_expression",
    InnerAttribute = "inner_attribute_item",
    IntegerLiteral = "integer_literal",
    Label = "label",
    LetChain = "let_chain",
    LetCondition = "let_condition",
    LetDeclaration = "let_declaration",
    Lifetime = "lifetime",
    LifetimeParameter = "lifetime_parameter",
    LineComment = "line_comment",
    LoopExpression = "loop_expression",
    MacroDefinition = "macro_definition",
    MacroInvocation = "macro_invocation",
    MacroRule = "macro_rule",
    MatchArm = "match_arm",
    MatchBlock = "match_block",
    MatchExpression = "match_expression",
    MatchPattern = "match_pattern",
    Metavariable = "metavariable",
    ModItem = "mod_item",
    MutPattern = "mut_pattern",
    MutableSpecifier = "mutable_specifier",
    NegativeLiteral = "negative_literal",
    NeverType = "never_type",
    OrPattern = "or_pattern",
    OrderedFields = "ordered_field_declaration_list",
    Parameter = "parameter",
    Parameters = "parameters",
    ParenthesizedExpression = "parenthesized_expression",
    PointerType = "pointer_type",
    PrimitiveType = "primitive_type",
    ProofText = "proof_text",
    QualifiedType = "qualified_type",
    RangeExpression = "range_expression",
    RangePattern = "range_pattern",
    RawStringLiteral = "raw_string_literal",
    RefPattern = "ref_pattern",
    ReferenceExpression = "reference_expression",
    ReferencePattern = "reference_pattern",
    ReferenceType = "reference_type",
    RemainingFieldPattern = "remaining_field_pattern",
    RemovedBound = "removed_trait_bound",
    ReturnExpression = "return_expression",
    ScopedIdentifier = "scoped_identifier",
    ScopedTypeIdentifier = "scoped_type_identifier",
    ScopedUseList = "scoped_use_list",
    SelfParameter = "self_parameter",
    SelfValue = "self",
    ShorthandFieldIdentifier = "shorthand_field_identifier",
    ShorthandFieldInitializer = "shorthand_field_initializer",
    SlicePattern = "slice_pattern",
    SourceFile = "source_file",
    StaticItem = "static_item",
    StringLiteral = "string_literal",
    StructExpression = "struct_expression",
    StructItem = "struct_item",
    StructPattern = "struct_pattern",
    Super = "super",
    TokenTree = "token_tree",
    TraitBounds = "trait_bounds",
    TraitItem = "trait_item",
    TryBlock = "try_block",
    TryExpression = "try_expression",
    TupleExpression = "tuple_expression",
    TuplePattern = "tuple_pattern",
    TupleStructPattern = "tuple_struct_pattern",
    TupleType = "tuple_type",
    TypeArguments = "type_arguments",
    TypeBinding = "type_binding",
    TypeCast = "type_cast_expression",
    TypeIdentifier = "type_identifier",
    TypeItem = "type_item",
    TypeParameter = "type_parameter",
    TypeParameters = "type_parameters",
    UnaryExpression = "unary_expression",
    UnionItem = "union_item",
    UnitExpression = "unit_expression",
    UnitType = "unit_type",
    UnsafeBlock = "unsafe_block",
    UseAsClause = "use_as_clause",
    UseBounds = "use_bounds",
    UseDeclaration = "use_declaration",
    UseList = "use_list",
    UseWildcard = "use_wildcard",
    VariadicParameter = "variadic_parameter",
    VisibilityModifier = "visibility_modifier",
    WhereClause = "where_clause",
    WherePredicate = "where_predicate",
    WhileExpression = "while_expression",
    YieldExpression = "yield_expression",
}

macro_rules! fields {
    ($($field:ident = $name:literal,)+) => {
        // `field` is a literal grammar field name.
        #[allow(clippy::enum_variant_names)]
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub(crate) enum Field { $($field,)+ }
        const FIELD_NAMES: &[&str] = &[$($name),+];
    };
}

fields! {
    Alias = "alias",
    Alternative = "alternative",
    Argument = "argument",
    Arguments = "arguments",
    Body = "body",
    Bounds = "bounds",
    Condition = "condition",
    Consequence = "consequence",
    DefaultType = "default_type",
    Element = "element",
    Field = "field",
    Function = "function",
    Left = "left",
    Length = "length",
    List = "list",
    Macro = "macro",
    Name = "name",
    Operator = "operator",
    Parameters = "parameters",
    Path = "path",
    Pattern = "pattern",
    ReturnType = "return_type",
    Right = "right",
    Trait = "trait",
    Type = "type",
    TypeArguments = "type_arguments",
    TypeParameters = "type_parameters",
    Value = "value",
}

/// Cache Rust's kind IDs to avoid comparing grammar names at every node.
fn kinds() -> &'static [Kind] {
    static KINDS: OnceLock<Vec<Kind>> = OnceLock::new();
    KINDS.get_or_init(|| {
        let tables = LANGUAGE.tables();
        let symbols = tables.symbol_names.iter().zip(&tables.symbol_metadata);
        let kinds = symbols.map(|(name, metadata)| {
            // Keywords such as `self` and `crate` are named nodes, but punctuation is not.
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
    fn field(self, field: Field) -> Option<Node<'t>>;
    fn text(self, source: &str) -> &str;
    fn place(self) -> Span;
    /// Named children excluding grammar extras such as comments.
    fn iter_parts(self) -> impl Iterator<Item = Node<'t>>;
    fn parts(self) -> Vec<Node<'t>> {
        self.iter_parts().collect()
    }
    fn part(self, kind: Kind) -> Option<Node<'t>>;
    /// Tests only anonymous tokens among direct children.
    fn has_token(self, token: &str) -> bool;
}

impl<'t> NodeExt<'t> for Node<'t> {
    fn k(self) -> Kind {
        if self.is_error() {
            return Kind::Error;
        }
        // A derived grammar shares node names, not Rust's numeric kind IDs.
        if self.language() != LANGUAGE.into() {
            return if self.is_named() {
                kind_from_name(self.kind())
            } else {
                Kind::Other
            };
        }
        let kind = kinds().get(usize::from(self.kind_id()));
        kind.copied().unwrap_or(Kind::Other)
    }

    fn field(self, field: Field) -> Option<Node<'t>> {
        self.child_by_field_name(FIELD_NAMES[field as usize])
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

    fn iter_parts(self) -> impl Iterator<Item = Node<'t>> {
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

/// Bound recursion in downstream syntax walkers.
pub(crate) const MAX_DEPTH: usize = 400;

/// Parse expansion text without retaining identifiers from skipped subtrees.
pub(crate) fn parse(language: Language, text: &str) -> Option<Tree> {
    parse_file(language, text).map(|(tree, _)| tree)
}

/// Return skipped identifier spans alongside the bounded tree. Reject the file
/// if one replacement pass still leaves excessively deep subtrees.
pub(crate) fn parse_file(language: Language, text: &str) -> Option<(Tree, Vec<Span>)> {
    let tree = parse_all(language, text)?;
    let deep = find_deep(&tree);
    if deep.is_empty() {
        return Some((tree, Vec::new()));
    }
    let mut left = text.as_bytes().to_vec();
    let mut names = Vec::new();
    for node in deep {
        // `{}` fits block and item bodies; `()` fits expressions, types and patterns.
        // Space padding preserves byte offsets outside the replacement.
        let place = node.byte_range();
        let nothing = if left[place.start] == b'{' {
            b"{}"
        } else {
            b"()"
        };
        left[place.clone()].fill(b' ');
        left[place.start..place.start + 2].copy_from_slice(nothing);
        let inside = node.descendants().filter(|node| node.k().is_name());
        names.extend(inside.map(NodeExt::place));
    }
    let tree = parse_all(language, std::str::from_utf8(&left).ok()?)?;
    find_deep(&tree).is_empty().then_some((tree, names))
}

impl Kind {
    pub(crate) fn is_name(self) -> bool {
        matches!(
            self,
            Self::Identifier
                | Self::TypeIdentifier
                | Self::FieldIdentifier
                | Self::ShorthandFieldIdentifier
        )
    }
}

/// Find replaceable subtrees at the cutoff without recursing into unbounded input.
fn find_deep(tree: &Tree) -> Vec<Node<'_>> {
    let mut deep = Vec::new();
    let mut around = vec![tree.root_node().children()];
    while let Some(children) = around.last_mut() {
        match children.next() {
            None => {
                around.pop();
            }
            Some(node) if around.len() < MAX_DEPTH => {
                // The subtree count includes this node. Even a chain needs one more
                // node per remaining level to reach the cutoff.
                if node.descendants().len() > MAX_DEPTH - around.len() {
                    around.push(node.children());
                }
            }
            // Exclude the two-byte placeholders even though they have children.
            Some(node) if node.children().next().is_some() && node.byte_range().len() > 2 => {
                deep.push(node);
            }
            Some(_) => {}
        }
    }
    deep
}

fn parse_all(language: Language, text: &str) -> Option<Tree> {
    thread_local! {
        static PARSER: RefCell<Option<Parser>> = const { RefCell::new(None) };
    }
    PARSER.with_borrow_mut(|slot| {
        let parser = match slot {
            Some(parser) if parser.language() == language => parser,
            _ => slot.insert(Parser::new(language)),
        };
        parser.parse(text)
    })
}
