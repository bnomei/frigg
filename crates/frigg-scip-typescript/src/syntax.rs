//! Parse trees of the TypeScript and TSX grammars, with node kinds as numbers.
//!
//! The grammars name their nodes with strings. Looking a string up for every node is slow, so the
//! kinds that matter here get an enum value once.

use std::borrow::Cow;
use std::cell::RefCell;
use std::ops::Range;
use std::sync::OnceLock;

use frigg_grammar_typescript::{LANGUAGE_TSX, LANGUAGE_TYPESCRIPT};
use frigg_syntax::{Node, Parser, Tree};

use crate::gaps::{Gaps, find_gaps};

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
    AbstractClass = "abstract_class_declaration",
    AbstractMethod = "abstract_method_signature",
    AccessibilityModifier = "accessibility_modifier",
    AddingTypeAnnotation = "adding_type_annotation",
    AmbientDeclaration = "ambient_declaration",
    Arguments = "arguments",
    Array = "array",
    ArrayPattern = "array_pattern",
    ArrayType = "array_type",
    ArrowFunction = "arrow_function",
    AsExpression = "as_expression",
    Asserts = "asserts",
    AssertsAnnotation = "asserts_annotation",
    Assignment = "assignment_expression",
    AssignmentPattern = "assignment_pattern",
    AugmentedAssignment = "augmented_assignment_expression",
    Await = "await_expression",
    Binary = "binary_expression",
    Break = "break_statement",
    Call = "call_expression",
    CallSignature = "call_signature",
    CatchClause = "catch_clause",
    Class = "class",
    ClassBody = "class_body",
    ClassDeclaration = "class_declaration",
    ClassHeritage = "class_heritage",
    ClassStaticBlock = "class_static_block",
    Comment = "comment",
    ComputedName = "computed_property_name",
    ConditionalType = "conditional_type",
    ConstructSignature = "construct_signature",
    ConstructorType = "constructor_type",
    Continue = "continue_statement",
    Decorator = "decorator",
    DoStatement = "do_statement",
    ElseClause = "else_clause",
    EnumAssignment = "enum_assignment",
    EnumBody = "enum_body",
    EnumDeclaration = "enum_declaration",
    EscapeSequence = "escape_sequence",
    ExportClause = "export_clause",
    ExportSpecifier = "export_specifier",
    ExportStatement = "export_statement",
    ExpressionStatement = "expression_statement",
    ExtendsClause = "extends_clause",
    ExtendsTypeClause = "extends_type_clause",
    False = "false",
    FinallyClause = "finally_clause",
    ForInStatement = "for_in_statement",
    ForStatement = "for_statement",
    FormalParameters = "formal_parameters",
    FunctionDeclaration = "function_declaration",
    FunctionExpression = "function_expression",
    FunctionSignature = "function_signature",
    FunctionType = "function_type",
    GeneratorFunction = "generator_function",
    GeneratorDeclaration = "generator_function_declaration",
    GenericType = "generic_type",
    Identifier = "identifier",
    IfStatement = "if_statement",
    ImplementsClause = "implements_clause",
    Import = "import",
    ImportAlias = "import_alias",
    ImportClause = "import_clause",
    ImportRequireClause = "import_require_clause",
    ImportSpecifier = "import_specifier",
    ImportStatement = "import_statement",
    IndexSignature = "index_signature",
    KeyofType = "index_type_query",
    InferType = "infer_type",
    Instantiation = "instantiation_expression",
    InterfaceBody = "interface_body",
    InterfaceDeclaration = "interface_declaration",
    InternalModule = "internal_module",
    IntersectionType = "intersection_type",
    JsxAttribute = "jsx_attribute",
    JsxClosing = "jsx_closing_element",
    JsxElement = "jsx_element",
    JsxExpression = "jsx_expression",
    JsxNamespaceName = "jsx_namespace_name",
    JsxOpening = "jsx_opening_element",
    JsxSelfClosing = "jsx_self_closing_element",
    JsxText = "jsx_text",
    LabeledStatement = "labeled_statement",
    LexicalDeclaration = "lexical_declaration",
    LiteralType = "literal_type",
    LookupType = "lookup_type",
    MappedTypeClause = "mapped_type_clause",
    Member = "member_expression",
    MetaProperty = "meta_property",
    MethodDefinition = "method_definition",
    MethodSignature = "method_signature",
    Module = "module",
    NamedImports = "named_imports",
    NamespaceExport = "namespace_export",
    NamespaceImport = "namespace_import",
    NestedIdentifier = "nested_identifier",
    NestedTypeIdentifier = "nested_type_identifier",
    New = "new_expression",
    NonNull = "non_null_expression",
    Null = "null",
    Number = "number",
    Object = "object",
    ObjectAssignmentPattern = "object_assignment_pattern",
    ObjectPattern = "object_pattern",
    ObjectType = "object_type",
    OmittingTypeAnnotation = "omitting_type_annotation",
    OptingTypeAnnotation = "opting_type_annotation",
    OptionalChain = "optional_chain",
    OptionalParameter = "optional_parameter",
    OptionalType = "optional_type",
    Pair = "pair",
    PairPattern = "pair_pattern",
    Parenthesized = "parenthesized_expression",
    ParenthesizedType = "parenthesized_type",
    PredefinedType = "predefined_type",
    PrivateIdentifier = "private_property_identifier",
    Program = "program",
    PropertyIdentifier = "property_identifier",
    PropertySignature = "property_signature",
    FieldDefinition = "public_field_definition",
    ReadonlyType = "readonly_type",
    Regex = "regex",
    RequiredParameter = "required_parameter",
    RestPattern = "rest_pattern",
    RestType = "rest_type",
    Return = "return_statement",
    Satisfies = "satisfies_expression",
    Sequence = "sequence_expression",
    ShorthandProperty = "shorthand_property_identifier",
    ShorthandPattern = "shorthand_property_identifier_pattern",
    Spread = "spread_element",
    StatementBlock = "statement_block",
    StringLiteral = "string",
    StringFragment = "string_fragment",
    Subscript = "subscript_expression",
    Super = "super",
    SwitchBody = "switch_body",
    SwitchCase = "switch_case",
    SwitchDefault = "switch_default",
    SwitchStatement = "switch_statement",
    TemplateLiteralType = "template_literal_type",
    TemplateString = "template_string",
    TemplateSubstitution = "template_substitution",
    TemplateType = "template_type",
    Ternary = "ternary_expression",
    This = "this",
    ThisType = "this_type",
    Throw = "throw_statement",
    True = "true",
    TryStatement = "try_statement",
    TupleType = "tuple_type",
    TypeAlias = "type_alias_declaration",
    TypeAnnotation = "type_annotation",
    TypeArguments = "type_arguments",
    TypeAssertion = "type_assertion",
    TypeIdentifier = "type_identifier",
    TypeParameter = "type_parameter",
    TypeParameters = "type_parameters",
    TypePredicate = "type_predicate",
    TypePredicateAnnotation = "type_predicate_annotation",
    TypeQuery = "type_query",
    Unary = "unary_expression",
    Undefined = "undefined",
    UnionType = "union_type",
    Update = "update_expression",
    VariableDeclaration = "variable_declaration",
    VariableDeclarator = "variable_declarator",
    WhileStatement = "while_statement",
    WithStatement = "with_statement",
    Yield = "yield_expression",
}

/// Which of the two grammars reads a file. They differ in `<T>x`, which is an element in TSX.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Dialect {
    TypeScript,
    Tsx,
}

impl Dialect {
    pub(crate) fn of(path: &str) -> Self {
        if path.ends_with(".tsx") {
            Self::Tsx
        } else {
            Self::TypeScript
        }
    }

    /// The kinds by the number that a node has for its kind.
    pub(crate) fn kinds(self) -> &'static [Kind] {
        static KINDS: [OnceLock<Vec<Kind>>; 2] = [OnceLock::new(), OnceLock::new()];
        KINDS[self as usize].get_or_init(|| {
            let tables = match self {
                Self::TypeScript => LANGUAGE_TYPESCRIPT.tables(),
                Self::Tsx => LANGUAGE_TSX.tables(),
            };
            let symbols = tables.symbol_names.iter().zip(&tables.symbol_metadata);
            let kinds = symbols.map(|(name, metadata)| {
                // `this`, `import` and others are named nodes and also tokens.
                if metadata.named {
                    kind_from_name(name)
                } else {
                    Kind::Other
                }
            });
            kinds.collect()
        })
    }
}

/// How deep a tree can be. Everything here walks trees with recursion, and the code decides how
/// deep they are.
pub(crate) const MAX_DEPTH: usize = 256;

/// A file without the parts that nobody can read.
pub(crate) struct Parsed {
    /// It has no errors.
    pub tree: Tree,
    /// What is nested too deeply.
    pub deep: Vec<Range<usize>>,
    /// Broken code.
    pub gaps: Gaps,
}

/// Parses a file. `None` if nothing in it can be read.
pub(crate) fn parse(dialect: Dialect, text: &str) -> Option<Parsed> {
    let mut tree = parse_all(dialect, text)?;
    let mut text = Cow::Borrowed(text);
    let mut gaps = Gaps::default();
    if tree.root_node().has_error() {
        gaps = find_gaps(dialect, &tree, &text);
        let mut left = text.as_bytes().to_vec();
        for gap in &gaps.places {
            left[gap.clone()].fill(b' ');
        }
        let left = String::from_utf8(left).ok()?;
        tree = parse_all(dialect, &left)?;
        if tree.root_node().has_error() {
            return None;
        }
        text = Cow::Owned(left);
    }
    let deep = find_deep(dialect, &tree)?;
    if deep.is_empty() {
        return Some(Parsed {
            tree,
            deep: Vec::new(),
            gaps,
        });
    }
    let mut left = text.as_bytes().to_vec();
    for (place, is_statement) in &deep {
        // `0` is an expression, a type, and with a semicolon a statement. The places of everything
        // else stay the same.
        left[place.clone()].fill(b' ');
        if *is_statement {
            left[place.end - 1] = b';';
        }
        left[place.start] = b'0';
    }
    let tree = parse_all(dialect, std::str::from_utf8(&left).ok()?)?;
    let is_done = find_deep(dialect, &tree)?.is_empty();
    let deep = deep.into_iter().map(|(place, _)| place).collect();
    is_done.then_some(Parsed { tree, deep, gaps })
}

/// Whether a node can be exchanged for a number: a statement, an expression or a type.
fn is_replaceable(kind: Kind, around: Kind) -> bool {
    match kind {
        // The body of a function cannot be left out.
        Kind::StatementBlock => matches!(
            around,
            Kind::StatementBlock
                | Kind::Program
                | Kind::IfStatement
                | Kind::ElseClause
                | Kind::ForStatement
                | Kind::ForInStatement
                | Kind::WhileStatement
                | Kind::DoStatement
                | Kind::SwitchCase
                | Kind::SwitchDefault
        ),
        kind => matches!(
            kind,
            Kind::AbstractClass
                | Kind::Array
                | Kind::ArrayType
                | Kind::ArrowFunction
                | Kind::AsExpression
                | Kind::Assignment
                | Kind::AugmentedAssignment
                | Kind::Await
                | Kind::Binary
                | Kind::Call
                | Kind::Class
                | Kind::ClassDeclaration
                | Kind::ConditionalType
                | Kind::ConstructorType
                | Kind::DoStatement
                | Kind::EnumDeclaration
                | Kind::ExpressionStatement
                | Kind::ForInStatement
                | Kind::ForStatement
                | Kind::FunctionDeclaration
                | Kind::FunctionExpression
                | Kind::FunctionType
                | Kind::GeneratorDeclaration
                | Kind::GeneratorFunction
                | Kind::GenericType
                | Kind::IfStatement
                | Kind::Instantiation
                | Kind::InterfaceDeclaration
                | Kind::InternalModule
                | Kind::IntersectionType
                | Kind::JsxElement
                | Kind::JsxSelfClosing
                | Kind::KeyofType
                | Kind::LabeledStatement
                | Kind::LexicalDeclaration
                | Kind::LookupType
                | Kind::Member
                | Kind::New
                | Kind::NonNull
                | Kind::Object
                | Kind::ObjectType
                | Kind::Parenthesized
                | Kind::ParenthesizedType
                | Kind::ReadonlyType
                | Kind::Return
                | Kind::Satisfies
                | Kind::Sequence
                | Kind::Subscript
                | Kind::SwitchStatement
                | Kind::TemplateString
                | Kind::Ternary
                | Kind::Throw
                | Kind::TryStatement
                | Kind::TupleType
                | Kind::TypeAlias
                | Kind::TypeAssertion
                | Kind::TypeQuery
                | Kind::Unary
                | Kind::UnionType
                | Kind::VariableDeclaration
                | Kind::WhileStatement
                | Kind::Yield
        ),
    }
}

/// Whether a node that can be exchanged is a statement.
fn is_statement(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::AbstractClass
            | Kind::ClassDeclaration
            | Kind::DoStatement
            | Kind::EnumDeclaration
            | Kind::ExpressionStatement
            | Kind::ForInStatement
            | Kind::ForStatement
            | Kind::FunctionDeclaration
            | Kind::GeneratorDeclaration
            | Kind::IfStatement
            | Kind::InterfaceDeclaration
            | Kind::InternalModule
            | Kind::LabeledStatement
            | Kind::LexicalDeclaration
            | Kind::Return
            | Kind::StatementBlock
            | Kind::SwitchStatement
            | Kind::Throw
            | Kind::TryStatement
            | Kind::TypeAlias
            | Kind::VariableDeclaration
            | Kind::WhileStatement
    )
}

/// Finds what is around the greatest depth that is allowed and has parts of its own, and whether
/// that is a statement. `None` if there is nothing that could be left out.
///
/// `a + b + c` and `A | B | C` are nested to the left. These are read without recursion, so they
/// count as one level.
fn find_deep(dialect: Dialect, tree: &Tree) -> Option<Vec<(Range<usize>, bool)>> {
    let kinds = dialect.kinds();
    let kind_of = |node: Node<'_>| {
        let kind = kinds.get(usize::from(node.kind_id())).copied();
        kind.unwrap_or(Kind::Other)
    };
    let is_chain = |kind| {
        matches!(
            kind,
            Kind::Binary | Kind::UnionType | Kind::IntersectionType
        )
    };
    let mut deep = Vec::<(Range<usize>, bool)>::new();
    // The last one of these is what is left out.
    let mut replaceable = Vec::<(usize, Range<usize>, bool)>::new();
    let mut around = vec![(tree.root_node().children(), 1, Kind::Other, 0)];
    while let Some((children, depth, kind, start)) = around.last_mut() {
        let Some(node) = children.next() else {
            around.pop();
            while replaceable
                .last()
                .is_some_and(|(at, ..)| *at > around.len())
            {
                replaceable.pop();
            }
            continue;
        };
        let around_kind = *kind;
        let own = kind_of(node);
        let goes_on = is_chain(own) && own == around_kind && node.start_byte() == *start;
        let depth = *depth + usize::from(!goes_on);
        if depth < MAX_DEPTH {
            around.push((node.children(), depth, own, node.start_byte()));
            if node.is_named() && is_replaceable(own, around_kind) {
                replaceable.push((around.len(), node.byte_range(), is_statement(own)));
            }
        } else if node.children().next().is_some() {
            let place = match replaceable.last() {
                _ if node.is_named()
                    && node.byte_range().len() > 1
                    && is_replaceable(own, around_kind) =>
                {
                    (node.byte_range(), is_statement(own))
                }
                Some((_, place, is_statement)) => (place.clone(), *is_statement),
                None => return None,
            };
            if deep
                .last()
                .is_none_or(|(last, _)| last.end <= place.0.start)
            {
                deep.push(place);
            }
        }
    }
    Some(deep)
}

pub(crate) fn is_word_part(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'$' | 0x80..)
}

/// The end of a comment, if one begins here.
pub(crate) fn skip_comment(bytes: &[u8], at: usize, end: usize) -> Option<usize> {
    let is_line = match bytes.get(at..at + 2)? {
        b"//" => true,
        b"/*" => false,
        _ => return None,
    };
    let mut at = at + 2;
    while at < end {
        if is_line && bytes[at] == b'\n' {
            return Some(at);
        }
        if !is_line && bytes[at] == b'*' && bytes.get(at + 1) == Some(&b'/') {
            return Some((at + 2).min(end));
        }
        at += 1;
    }
    Some(end)
}

/// The end of a string in quotes, if one begins here. It ends with the line at the latest.
pub(crate) fn skip_string(bytes: &[u8], at: usize, end: usize) -> Option<usize> {
    let quote = *bytes.get(at)?;
    if !matches!(quote, b'"' | b'\'') {
        return None;
    }
    let mut at = at + 1;
    while at < end && bytes[at] != b'\n' {
        if bytes[at] == quote {
            return Some(at + 1);
        }
        at += 1 + usize::from(bytes[at] == b'\\');
    }
    Some(at.min(end))
}

/// Everything in a part of the text that could be a name. It is used where there is no tree.
///
/// Texts are left out, except in a line in which one does not end: nobody knows where it begins.
/// One with `${` in it is a part of a longer text with values.
pub(crate) fn words(text: &str, part: Range<usize>) -> Vec<Range<usize>> {
    let bytes = text.as_bytes();
    let next_byte = |at: usize| {
        let mut rest = bytes[at..part.end].iter().copied();
        rest.find(|byte| !byte.is_ascii_whitespace()).unwrap_or(0)
    };
    let mut words = Vec::new();
    let mut last = 0;
    let mut last_word = "";
    let mut at = part.start;
    // The first quote in a line, how many words are before it, and where quotes count again.
    let mut first = None;
    let mut plain_end = 0;
    let mut is_line_start = true;
    while at < part.end {
        if bytes[at] == b'\n' {
            first = None;
            is_line_start = true;
        }
        if let Some(end) = skip_comment(bytes, at, part.end) {
            at = end;
            continue;
        }
        let start = at;
        if bytes[at].is_ascii_whitespace() {
            at += 1;
            continue;
        }
        // Texts and numbers can name properties, as in `{ "a": 1, 2: 3 }`.
        let can_be_key = std::mem::replace(&mut is_line_start, false)
            || matches!(last, b'{' | b',' | b';' | b'}');
        let is_key = |end: usize| {
            let rest = text[end..part.end].trim_ascii_start();
            can_be_key && (rest.starts_with(':') || rest.starts_with("?:"))
        };
        if at >= plain_end
            && let Some(end) = skip_string(bytes, at, part.end)
        {
            let (quote, count) = *first.get_or_insert((at, words.len()));
            if end < start + 2 || bytes[end - 1] != bytes[start] {
                words.truncate(count);
                (at, plain_end, last) = (quote + 1, end, 0);
                continue;
            }
            let inner = start + 1..end - 1;
            if text[inner.clone()].contains("${") {
                (at, plain_end, last) = (start + 1, end, 0);
                continue;
            }
            at = end;
            // `a["b"]` names a member, and `from "b"` a module.
            let is_module = matches!(last_word, "from" | "import" | "require");
            let is_name = last == b'[' && next_byte(at) == b']' || is_key(at) || is_module;
            last_word = "";
            if is_name && !inner.is_empty() && !text[inner.clone()].contains('\\') {
                words.push(inner);
            }
            last = b'"';
            continue;
        }
        while at < part.end && is_word_part(bytes[at]) {
            at += 1;
        }
        if at == start {
            last = bytes[at];
            if last != b'(' {
                last_word = "";
            }
            at += 1;
            continue;
        }
        let word = &text[start..at];
        last_word = word;
        let is_attribute = matches!(word, "class" | "for") && bytes.get(at) == Some(&b'=');
        let is_name = match bytes[start].is_ascii_digit() {
            true => is_key(at),
            false => is_attribute || is_name(word, last, next_byte(at)),
        };
        if is_name {
            let is_private = start > part.start && bytes[start - 1] == b'#';
            words.push(start - usize::from(is_private)..at);
        }
        last = b'a';
    }
    words
}

/// Whether a word between two signs can be a name. Most keywords can be names of members, and
/// some can be names of everything.
fn is_name(word: &str, before: u8, after: u8) -> bool {
    let is_member = before == b'.' || (matches!(before, b'{' | b',') && after == b':');
    match word {
        "abstract" | "as" | "async" | "await" | "declare" | "from" | "get" | "infer" | "is"
        | "keyof" | "namespace" | "of" | "readonly" | "satisfies" | "set" | "type" => {
            let goes_on = is_word_part(after) || matches!(after, b'{' | b'[' | b'*' | b'"' | b'\'');
            is_member || !goes_on
        }
        // Mostly types, but no keywords for values.
        "any" | "bigint" | "boolean" | "never" | "number" | "object" | "string" | "symbol"
        | "unknown" => {
            let is_value = matches!(after, b'.' | b'(' | b':' | b'=' | b'?') && before != b':';
            is_member || is_value || before == b'('
        }
        "break" | "case" | "catch" | "class" | "const" | "continue" | "debugger" | "default"
        | "delete" | "do" | "else" | "enum" | "export" | "extends" | "false" | "finally"
        | "for" | "function" | "if" | "implements" | "import" | "in" | "instanceof"
        | "interface" | "let" | "new" | "null" | "private" | "protected" | "public" | "return"
        | "static" | "super" | "switch" | "this" | "throw" | "true" | "try" | "typeof"
        | "undefined" | "var" | "void" | "while" | "with" | "yield" => is_member,
        _ => true,
    }
}

pub(crate) fn parse_all(dialect: Dialect, text: &str) -> Option<Tree> {
    thread_local! {
        static PARSERS: RefCell<[Parser; 2]> = RefCell::new([
            Parser::new(LANGUAGE_TYPESCRIPT.into()),
            Parser::new(LANGUAGE_TSX.into()),
        ]);
    }
    PARSERS.with_borrow_mut(|parsers| parsers[dialect as usize].parse(text))
}

/// Text of a node.
pub(crate) fn text_of<'a>(node: Node<'_>, source: &'a str) -> &'a str {
    source.get(node.byte_range()).unwrap_or("")
}

/// Whether a keyword or punctuation is a direct child.
pub(crate) fn has_token(node: Node<'_>, token: &str) -> bool {
    node.children()
        .any(|child| !child.is_named() && child.kind() == token)
}
