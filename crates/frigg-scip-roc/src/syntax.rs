//! Parses Roc source and maps numeric grammar symbols to the node kinds used
//! by declaration extraction, legacy syntax recovery and name resolution.

use std::cell::RefCell;
use std::sync::OnceLock;

use frigg_grammar_roc::LANGUAGE;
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
    Alias = "alias_type_def",
    AnnotatedName = "annotation_pre_colon",
    Annotation = "annotation_type_def",
    Lambda = "anon_fun_expr",
    AppHeader = "app_header",
    ApplyType = "apply_type",
    TypeArgument = "apply_type_arg",
    Parameters = "argument_patterns",
    As = "as",
    AsPattern = "as_pattern",
    BinaryOperators = "bin_op_expr",
    Block = "body_expression",
    TypeVariable = "bound_variable",
    Break = "break_expr",
    Char = "char",
    ConcreteType = "concrete_type",
    BothPattern = "conjunct_pattern",
    ConsPattern = "cons_pattern",
    Const = "const",
    ConstPattern = "const_pattern",
    Crash = "crash_expr",
    Dbg = "dbg_expr",
    DeclaredPattern = "decl_left",
    DefaultValue = "default_value",
    EitherPattern = "disjunct_pattern",
    DocComment = "doc_comment",
    Return = "early_return_expr",
    Else = "else",
    ElseIf = "else_if",
    Expect = "expect",
    Exposing = "exposing",
    Body = "expr_body",
    FieldAccess = "field_access_expr",
    FieldName = "field_name",
    FieldProjection = "field_projection_expr",
    File = "file",
    Float = "float",
    For = "for_expr",
    Call = "function_call_pnc_expr",
    FunctionType = "function_type",
    ExposedName = "ident",
    Identifier = "identifier",
    NamePattern = "identifier_pattern",
    Guard = "if",
    If = "if_expr",
    Import = "import_expr",
    ImportFile = "import_file_expr",
    ImportName = "import_ident",
    ImportPath = "import_path",
    AnyType = "inferred",
    DerivedMethod = "inferred_associated_annotation",
    Interpolation = "interpolation_char",
    LineComment = "line_comment",
    List = "list_expr",
    ListPattern = "list_pattern",
    LiteralSuffix = "literal_type_suffix",
    MatchBranch = "match_branch",
    Match = "match_expr",
    MatchWord = "match",
    Module = "module",
    ModuleHeader = "module_header",
    MultilineString = "multiline_string",
    VariablePattern = "mutable_pattern",
    NominalValue = "nominal_constructor_expr",
    NominalPattern = "nominal_constructor_pattern",
    Members = "nominal_methods",
    NominalRecord = "nominal_record_expr",
    NominalRecordPattern = "nominal_record_pattern",
    Nominal = "nominal_type_def",
    SuffixedNumber = "number_with_suffix",
    Opaque = "opaque_type_def",
    Operator = "operator",
    OperatorFunction = "operator_as_function_expr",
    OperatorName = "operator_identifier",
    OptionalAccess = "optional_access",
    OptionalField = "optional_field",
    PackageHeader = "package_header",
    PackageRef = "package_ref",
    PackageUri = "package_uri",
    ParenthesizedPattern = "paren_pattern",
    Parenthesized = "parenthesized_expr",
    ParenthesizedType = "parenthesized_type",
    PlatformExposed = "platform_exposed_item",
    PlatformHeader = "platform_header",
    PlatformRef = "platform_ref",
    Prefixed = "prefixed_expression",
    ProvidedNames = "provides_list",
    RecordBuilder = "record_builder_suffix",
    Record = "record_expr",
    RecordField = "record_field_expr",
    RecordFieldPattern = "record_field_pattern",
    RecordFieldType = "record_field_type",
    RecordPattern = "record_pattern",
    RecordType = "record_type",
    RequiresFor = "requires_for_clause",
    Spread = "spread_expr",
    SpreadPattern = "spread_pattern",
    SpreadType = "spread_type",
    WhereMethod = "static_dispatch",
    WhereList = "static_dispatch_list",
    WhereTarget = "static_dispatch_target",
    String = "string",
    StringCapture = "string_pattern_capture",
    Suffixed = "suffix_op_expr",
    SuffixOperator = "suffix_operator",
    Tag = "tag",
    TagValue = "tag_expr",
    TagPattern = "tag_pattern",
    TagType = "tag_type",
    TagsType = "tags_type",
    Targets = "targets",
    Then = "then",
    Todo = "todo_expr",
    TupleAccess = "tuple_access_expr",
    Tuple = "tuple_expr",
    TuplePattern = "tuple_pattern",
    TupleType = "tuple_type",
    TypedName = "typed_ident",
    TypedString = "typed_string",
    Value = "value_declaration",
    Var = "var_declaration",
    Variable = "variable_expr",
    WhereAlias = "where_alias_def",
    WhereType = "where_implements",
    While = "while_expr",
    Wildcard = "wildcard_pattern",
}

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

pub(crate) trait NodeExt<'t>: Copy {
    fn k(self) -> Kind;
    fn text(self, source: &str) -> &str;
    /// Named children without comments.
    fn parts(self) -> impl Iterator<Item = Node<'t>>;
    /// The first child of this kind.
    fn part(self, kind: Kind) -> Option<Node<'t>>;
    fn field(self, name: &str) -> Option<Node<'t>>;
    /// All children in a field, without punctuation and comments.
    fn fields(self, name: &'static str) -> impl Iterator<Item = Node<'t>>;
    fn is_type(self) -> bool;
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
        self.named_children()
            .filter(|child| !matches!(child.k(), Kind::LineComment | Kind::DocComment))
    }

    fn part(self, kind: Kind) -> Option<Node<'t>> {
        self.children().find(|child| child.k() == kind)
    }

    fn field(self, name: &str) -> Option<Node<'t>> {
        self.child_by_field_name(name)
    }

    fn fields(self, name: &'static str) -> impl Iterator<Item = Node<'t>> {
        self.parts()
            .filter(move |child| child.field_name() == Some(name))
    }

    fn is_type(self) -> bool {
        matches!(
            self.k(),
            Kind::ApplyType
                | Kind::TypeVariable
                | Kind::FunctionType
                | Kind::AnyType
                | Kind::ParenthesizedType
                | Kind::RecordType
                | Kind::TagsType
                | Kind::TupleType
                | Kind::WhereType
        )
    }
}

/// Keeps trees with recoverable syntax errors, but rejects a parser cutoff.
pub(crate) fn parse(text: &str) -> Option<Tree> {
    thread_local! {
        static PARSER: RefCell<Parser> = RefCell::new(Parser::new(LANGUAGE.into()));
    }
    let tree = PARSER.with_borrow_mut(|parser| parser.parse(text))?;
    (!tree.parser_gave_up()).then_some(tree)
}

/// Words and byte offsets, including optional leading `$` and trailing `!`.
pub(crate) fn words(text: &str) -> impl Iterator<Item = (usize, &str)> {
    let is_word = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_' || !byte.is_ascii();
    let bytes = text.as_bytes();
    let mut at = 0;
    std::iter::from_fn(move || {
        while at < bytes.len() && !is_word(bytes[at]) && bytes[at] != b'$' {
            at += 1;
        }
        let start = at;
        while at < bytes.len() && bytes[at] == b'$' {
            at += 1;
        }
        while at < bytes.len() && is_word(bytes[at]) {
            at += 1;
        }
        if at < bytes.len() && bytes[at] == b'!' && at > start {
            at += 1;
        }
        text.get(start..at)
            .filter(|word| !word.is_empty())
            .map(|word| (start, word))
    })
}
