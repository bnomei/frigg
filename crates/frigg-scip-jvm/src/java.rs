//! Reads Java files with the Tree-sitter grammar.

use std::cell::RefCell;
use std::sync::OnceLock;

use frigg_grammar_java::LANGUAGE;
use frigg_scip::{Budget, Name};
use frigg_syntax::{Node, Parser, Tree};

use crate::ast::{
    Argument, Ast, Body, Call, Catch, Class, ClassIndex, ClassKind, Condition, Construct,
    Constructed, Entry, Expr, ExprId, Flags, For, ForEach, Ident, If, Lambda, Language, Literal,
    MAX_PARAMETERS, Made, Member, MemberIndex, MemberKind, New, Operator, Owner, Parameter,
    Pattern, Primitive, Span, Super, Try, TypeId, TypeParameter, TypePart, TypeRef, Variable, When,
    Word,
};
use crate::builder::{Breaks, Builder};
use crate::lexer;
use crate::lombok::Lombok;
use crate::repair::repair;

macro_rules! node_kinds {
    ($($kind:ident = $name:literal,)+) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub(crate) enum Kind { Other, Error, $($kind,)+ }

        fn kind_from_name(name: &str) -> Kind {
            match name { $($name => Kind::$kind,)+ _ => Kind::Other }
        }
    };
}

node_kinds! {
    AnnotatedType = "annotated_type",
    Annotation = "annotation",
    AnnotationElement = "annotation_type_element_declaration",
    AnnotationType = "annotation_type_declaration",
    ArrayAccess = "array_access",
    ArrayCreation = "array_creation_expression",
    ArrayInitializer = "array_initializer",
    ArrayType = "array_type",
    Assignment = "assignment_expression",
    Asterisk = "asterisk",
    BinaryExpression = "binary_expression",
    BinaryInteger = "binary_integer_literal",
    Block = "block",
    BooleanType = "boolean_type",
    Break = "break_statement",
    Cast = "cast_expression",
    CatchClause = "catch_clause",
    CatchParameter = "catch_formal_parameter",
    CatchType = "catch_type",
    Character = "character_literal",
    ClassBody = "class_body",
    ClassDeclaration = "class_declaration",
    ClassLiteral = "class_literal",
    CompactConstructor = "compact_constructor_declaration",
    ConstantDeclaration = "constant_declaration",
    Constructor = "constructor_declaration",
    ConstructorBody = "constructor_body",
    Continue = "continue_statement",
    DecimalFloat = "decimal_floating_point_literal",
    DecimalInteger = "decimal_integer_literal",
    Dimensions = "dimensions",
    DimensionsExpression = "dimensions_expr",
    Do = "do_statement",
    ElementArray = "element_value_array_initializer",
    ElementPair = "element_value_pair",
    EnhancedFor = "enhanced_for_statement",
    EnumBody = "enum_body",
    EnumBodyDeclarations = "enum_body_declarations",
    EnumConstant = "enum_constant",
    EnumDeclaration = "enum_declaration",
    ExplicitConstructor = "explicit_constructor_invocation",
    ExpressionStatement = "expression_statement",
    ExtendsInterfaces = "extends_interfaces",
    False = "false",
    FieldAccess = "field_access",
    FieldDeclaration = "field_declaration",
    Finally = "finally_clause",
    FloatType = "floating_point_type",
    For = "for_statement",
    FormalParameter = "formal_parameter",
    FormalParameters = "formal_parameters",
    GenericType = "generic_type",
    Guard = "guard",
    HexFloat = "hex_floating_point_literal",
    HexInteger = "hex_integer_literal",
    Identifier = "identifier",
    If = "if_statement",
    Import = "import_declaration",
    InferredParameters = "inferred_parameters",
    Instanceof = "instanceof_expression",
    IntegralType = "integral_type",
    InterfaceDeclaration = "interface_declaration",
    Labeled = "labeled_statement",
    Lambda = "lambda_expression",
    LocalVariable = "local_variable_declaration",
    MarkerAnnotation = "marker_annotation",
    MethodDeclaration = "method_declaration",
    MethodInvocation = "method_invocation",
    MethodReference = "method_reference",
    Modifiers = "modifiers",
    Module = "module_declaration",
    Null = "null_literal",
    ObjectCreation = "object_creation_expression",
    OctalInteger = "octal_integer_literal",
    Package = "package_declaration",
    Parenthesized = "parenthesized_expression",
    Pattern = "pattern",
    Permits = "permits",
    RecordComponent = "record_pattern_component",
    RecordDeclaration = "record_declaration",
    RecordPattern = "record_pattern",
    RecordPatternBody = "record_pattern_body",
    Resource = "resource",
    Return = "return_statement",
    ScopedIdentifier = "scoped_identifier",
    ScopedType = "scoped_type_identifier",
    SpreadParameter = "spread_parameter",
    StaticInitializer = "static_initializer",
    String = "string_literal",
    Super = "super",
    SuperInterfaces = "super_interfaces",
    Superclass = "superclass",
    SwitchExpression = "switch_expression",
    SwitchGroup = "switch_block_statement_group",
    SwitchLabel = "switch_label",
    SwitchRule = "switch_rule",
    Synchronized = "synchronized_statement",
    Template = "template_expression",
    Ternary = "ternary_expression",
    This = "this",
    Throw = "throw_statement",
    Throws = "throws",
    True = "true",
    Try = "try_statement",
    TryWithResources = "try_with_resources_statement",
    TypeArguments = "type_arguments",
    TypeBound = "type_bound",
    TypeIdentifier = "type_identifier",
    TypeList = "type_list",
    TypeParameter = "type_parameter",
    TypeParameters = "type_parameters",
    TypePattern = "type_pattern",
    Unary = "unary_expression",
    Update = "update_expression",
    VariableDeclarator = "variable_declarator",
    VoidType = "void_type",
    While = "while_statement",
    Wildcard = "wildcard",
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
            false => Kind::Other,
        });
        kinds.collect()
    })
}

pub(crate) fn kind(node: Node<'_>) -> Kind {
    if node.is_error() {
        return Kind::Error;
    }
    let kind = kinds().get(usize::from(node.kind_id()));
    kind.copied().unwrap_or(Kind::Other)
}

fn span(node: Node<'_>) -> Span {
    Span {
        start: node.start_byte() as u32,
        end: node.end_byte() as u32,
    }
}

/// Named children without comments and errors.
pub(crate) fn parts(node: Node<'_>) -> impl Iterator<Item = Node<'_>> {
    node.named_children().filter(|child| !child.is_extra())
}

pub(crate) fn part(node: Node<'_>, wanted: Kind) -> Option<Node<'_>> {
    node.children().find(|child| kind(*child) == wanted)
}

fn has_token(node: Node<'_>, token: &str) -> bool {
    let mut children = node.children();
    children.any(|child| !child.is_named() && child.kind() == token)
}

fn parse(text: &str) -> Option<Tree> {
    thread_local! {
        static PARSER: RefCell<Parser> = RefCell::new(Parser::new(LANGUAGE.into()));
    }
    PARSER.with_borrow_mut(|parser| parser.parse(text))
}

/// The words that are never names.
const KEYWORDS: &[&str] = &[
    "abstract",
    "assert",
    "boolean",
    "break",
    "byte",
    "case",
    "catch",
    "char",
    "class",
    "const",
    "continue",
    "default",
    "do",
    "double",
    "else",
    "enum",
    "extends",
    "final",
    "finally",
    "float",
    "for",
    "goto",
    "if",
    "implements",
    "import",
    "instanceof",
    "int",
    "interface",
    "long",
    "native",
    "new",
    "package",
    "private",
    "protected",
    "public",
    "return",
    "short",
    "static",
    "strictfp",
    "switch",
    "synchronized",
    "throw",
    "throws",
    "transient",
    "try",
    "void",
    "volatile",
    "while",
];

pub(crate) fn read(text: &str, budget: &Budget) -> Ast {
    let mut reader = Reader {
        b: Builder::new(Language::Java, budget),
        breaks: Breaks::default(),
        label: None,
        text,
        lombok: Lombok::new(text),
    };
    // The parser looks for the end of a comment at each of its signs.
    let tree = lexer::is_java_closed(text).then(|| parse(text)).flatten();
    let tree = match tree {
        Some(tree)
            if tree.root_node().has_error()
                && !tree.parser_gave_up()
                && text.len() <= MAX_REPAIRED =>
        {
            repair(text).and_then(|text| parse(&text)).or(Some(tree))
        }
        tree => tree,
    };
    match tree {
        Some(tree)
            if !tree.parser_gave_up()
                && (!tree.root_node().has_error() || lexer::count_java_blocks(text).is_some()) =>
        {
            reader.file(tree.root_node());
        }
        _ => reader.b.ast.is_cut = true,
    }
    reader.b.ast
}

/// The longest text in bytes that is parsed a second time. Damaged text takes the parser seconds
/// for a megabyte.
const MAX_REPAIRED: usize = 1 << 19;

struct Reader<'s> {
    b: Builder<'s>,
    breaks: Breaks<'s>,
    /// That of the loop that is read next.
    label: Option<&'s str>,
    text: &'s str,
    lombok: Lombok,
}

impl<'s> Reader<'s> {
    fn text(&self, node: Node<'_>) -> &'s str {
        self.text.get(node.byte_range()).unwrap_or("")
    }

    fn ident(&mut self, node: Node<'_>) -> Ident {
        self.ident_at(self.text(node), span(node))
    }

    fn ident_at(&mut self, text: &str, place: Span) -> Ident {
        // The parser takes the next word for a name where one is missing.
        if KEYWORDS.binary_search(&text).is_ok() {
            self.b.broken();
        }
        self.b.ident(text, place)
    }

    /// The name of a declaration.
    fn word(&self, ident: Ident) -> Word {
        let range = ident.span.start as usize..ident.span.end as usize;
        Word::new(self.text.get(range).unwrap_or_default(), ident.span)
    }

    fn name(&mut self, node: Node<'_>) -> Ident {
        match node.child_by_field_name("name") {
            Some(name) => self.ident(name),
            None => Ident::default(),
        }
    }

    /// Goes one level deeper, or leaves out what is there.
    fn deeper<T: Default>(&mut self, read: impl FnOnce(&mut Self) -> T) -> T {
        let budget = self.b.budget;
        if let Some(value) = budget.deeper(|| read(self)) {
            return value;
        }
        self.b.ast.is_cut = true;
        T::default()
    }

    /// Reads something for [`Ast::facts`], or not.
    fn placed<T>(&mut self, is_fact: bool, read: impl FnOnce(&mut Self) -> T) -> T {
        let before = std::mem::replace(&mut self.b.is_fact, is_fact);
        let value = read(self);
        self.b.is_fact = before;
        value
    }

    fn file(&mut self, root: Node<'_>) {
        let mut loose = Vec::new();
        for node in root.children() {
            let is_declared = !matches!(kind(node), Kind::Package | Kind::Import);
            if node.has_error() && (!is_declared || is_broken(node)) {
                self.b.broken();
            }
            match kind(node) {
                Kind::Package => {
                    for part in parts(node) {
                        match kind(part) {
                            Kind::Annotation | Kind::MarkerAnnotation => self.annotation(part),
                            _ => {
                                let path = self.path(part);
                                let path = path.iter().map(|name| self.word(*name));
                                self.b.ast.facts.package = path.collect();
                            }
                        }
                    }
                }
                Kind::Import => self.import(node),
                Kind::Module | Kind::Error => {}
                Kind::MethodDeclaration | Kind::FieldDeclaration => loose.push(node),
                _ if self.declaration(node) => {}
                _ if node.is_named() && !node.is_extra() => loose.push(node),
                _ => {}
            }
        }
        if !loose.is_empty() {
            // Where something is wrong, methods can seem to be outside of their class.
            self.b.ast.is_cut |= root.has_error();
            // Java 25 has files without a class around their methods.
            let class = Class {
                kind: ClassKind::File,
                ..Class::default()
            };
            self.class(class, |reader, _| {
                for node in loose {
                    if !reader.declaration(node) {
                        reader.b.broken();
                    }
                }
            });
        }
    }

    fn class(
        &mut self,
        class: Class,
        read: impl FnOnce(&mut Reader<'s>, ClassIndex),
    ) -> ClassIndex {
        let index = self.b.class(class);
        let around = self.b.enter(Owner::Class(index));
        read(self, index);
        self.b.leave(around);
        index
    }

    fn within(&mut self, member: MemberIndex, read: impl FnOnce(&mut Self)) {
        let around = self.b.enter(Owner::Member(member));
        read(self);
        self.b.leave(around);
    }

    /// Adds a member. `read` fills in the rest and gets its number.
    fn member(&mut self, member: Member, read: impl FnOnce(&mut Reader<'s>, MemberIndex)) {
        let index = self.b.member(member);
        self.within(index, |reader| read(reader, index));
    }

    /// The names in `a.b.c`.
    fn path(&mut self, node: Node<'_>) -> Box<[Ident]> {
        let mut path = Vec::new();
        let mut at = node;
        while matches!(
            kind(at),
            Kind::ScopedIdentifier | Kind::FieldAccess | Kind::ScopedType
        ) {
            let mut names = parts(at);
            let (Some(scope), Some(name)) = (names.next(), names.last()) else {
                break;
            };
            path.push(self.ident(name));
            at = scope;
        }
        path.push(self.ident(at));
        path.reverse();
        self.b.check_path(path.len());
        path.into()
    }

    fn import(&mut self, node: Node<'_>) {
        let mut words = self.text(node).split_ascii_whitespace();
        let is_module = words.nth(1) == Some("module");
        let Some(path) = parts(node).find(|part| kind(*part) != Kind::Asterisk) else {
            return;
        };
        let path = self.path(path);
        let first = path.first();
        self.lombok.is_imported |= first.is_some_and(|first| first.name == Name::of("lombok"));
        // A module has a package with its name, and many others that nobody knows here.
        let is_star = is_module || part(node, Kind::Asterisk).is_some();
        self.b
            .import(&path, None, is_star, has_token(node, "static"), self.text);
    }

    /// The modifiers of a declaration. Adds the annotations among them.
    fn modifiers(&mut self, node: Node<'_>) -> Flags {
        let mut flags = match self.b.owner {
            Owner::Class(_) if self.is_in_interface() => Flags::default(),
            _ => Flags::PACKAGE,
        };
        let Some(modifiers) = part(node, Kind::Modifiers) else {
            return flags;
        };
        let is_access = |node: &Node<'_>| matches!(node.kind(), "public" | "protected" | "private");
        if modifiers.children().filter(is_access).count() > 1 {
            // The first one belongs to something that is not there yet.
            self.b.broken();
        }
        for modifier in modifiers.children() {
            match kind(modifier) {
                Kind::Annotation | Kind::MarkerAnnotation => {
                    let name = modifier.child_by_field_name("name");
                    let name = name.map_or("", |name| self.text(name));
                    if name == "Override" || name.ends_with(".Override") {
                        flags.add(Flags::OVERRIDE);
                    } else if self.lombok.is_generator(name) {
                        flags.add(Flags::GENERATED_MEMBERS);
                    }
                    self.annotation(modifier);
                }
                _ => match modifier.kind() {
                    "static" => flags.add(Flags::STATIC),
                    "abstract" => flags.add(Flags::ABSTRACT),
                    "private" => {
                        flags.remove(Flags::PACKAGE);
                        flags.add(Flags::PRIVATE);
                    }
                    "protected" => {
                        flags.remove(Flags::PACKAGE);
                        flags.add(Flags::PROTECTED);
                    }
                    "public" => flags.remove(Flags::PACKAGE),
                    _ => {}
                },
            }
        }
        flags
    }

    fn annotation(&mut self, node: Node<'_>) {
        let owner = self.b.owner;
        self.placed(false, |reader| {
            let Some(name) = node.child_by_field_name("name") else {
                return;
            };
            let ty = reader.named(name);
            let arguments = node.child_by_field_name("arguments");
            let arguments = arguments.into_iter().flat_map(parts).map(|argument| {
                let name = argument.child_by_field_name("key");
                let is_pair = kind(argument) == Kind::ElementPair;
                let value = match is_pair {
                    true => argument.child_by_field_name("value"),
                    false => Some(argument),
                };
                Argument {
                    name: match is_pair {
                        true => name.map(|name| reader.ident(name)),
                        false => None,
                    },
                    value: reader.optional(value),
                    is_spread: false,
                }
            });
            let arguments = arguments.collect();
            reader.b.annotation(owner, ty, arguments);
        });
    }

    fn annotations_in(&mut self, node: Node<'_>) {
        for child in node.children() {
            if matches!(kind(child), Kind::Annotation | Kind::MarkerAnnotation) {
                self.annotation(child);
            }
        }
    }

    // Types.

    fn ty(&mut self, node: Node<'_>) -> TypeId {
        let ty = self.deeper(|reader| reader.type_ref(node));
        self.b.ty(ty)
    }

    fn named(&mut self, node: Node<'_>) -> TypeId {
        let path = self.path(node);
        let path = path.iter().map(|name| TypePart {
            name: *name,
            arguments: Box::default(),
        });
        let path = path.collect::<Vec<_>>();
        self.b.ty(TypeRef::Named(path.into()))
    }

    fn type_ref(&mut self, node: Node<'_>) -> TypeRef {
        match kind(node) {
            Kind::VoidType => TypeRef::Void,
            Kind::BooleanType | Kind::IntegralType | Kind::FloatType => {
                Primitive::from_java(self.text(node)).map_or(TypeRef::Unknown, TypeRef::Primitive)
            }
            Kind::TypeIdentifier | Kind::Identifier | Kind::ScopedType | Kind::GenericType => {
                self.type_path(node)
            }
            Kind::ScopedIdentifier | Kind::FieldAccess => {
                let path = self.path(node);
                let path = path.iter().map(|name| TypePart {
                    name: *name,
                    arguments: Box::default(),
                });
                TypeRef::Named(path.collect::<Vec<_>>().into())
            }
            Kind::ArrayType => {
                let Some(element) = node.child_by_field_name("element") else {
                    return TypeRef::Unknown;
                };
                let element = self.ty(element);
                let dimensions = node.child_by_field_name("dimensions");
                let depth = dimensions.map_or(1, dimension_count);
                self.array(element, depth)
            }
            Kind::AnnotatedType => {
                self.annotations_in(node);
                match parts(node).last() {
                    Some(inner) => self.deeper(|reader| reader.type_ref(inner)),
                    None => TypeRef::Unknown,
                }
            }
            Kind::Wildcard => {
                self.annotations_in(node);
                let is_super = part(node, Kind::Super).is_some();
                let bound = parts(node).filter(|part| {
                    !matches!(
                        kind(*part),
                        Kind::Super | Kind::Annotation | Kind::MarkerAnnotation
                    )
                });
                match bound.last() {
                    Some(bound) if is_super => TypeRef::In(self.ty(bound)),
                    Some(bound) => TypeRef::Out(self.ty(bound)),
                    None => TypeRef::Any,
                }
            }
            _ => TypeRef::Unknown,
        }
    }

    /// `a.b.Outer<A>.Inner<B>`.
    fn type_path(&mut self, node: Node<'_>) -> TypeRef {
        let mut path = Vec::new();
        let mut arguments = Box::default();
        let mut at = Some(node);
        while let Some(node) = at {
            at = None;
            match kind(node) {
                Kind::GenericType => {
                    if let Some(list) = part(node, Kind::TypeArguments) {
                        self.annotations_in(list);
                        arguments = parts(list).map(|argument| self.ty(argument)).collect();
                    }
                    at = parts(node).find(|part| kind(*part) != Kind::TypeArguments);
                }
                Kind::ScopedType => {
                    self.annotations_in(node);
                    let mut names = parts(node);
                    let scope = names.next();
                    let Some(name) = names.last() else {
                        return TypeRef::Unknown;
                    };
                    path.push(TypePart {
                        name: self.ident(name),
                        arguments: std::mem::take(&mut arguments),
                    });
                    at = scope;
                }
                Kind::TypeIdentifier | Kind::Identifier => {
                    let text = self.text(node);
                    let mut end = node.end_byte();
                    // One word for the parser can be several after a repair.
                    for part in text.rsplit('.') {
                        let start = end - part.len();
                        let name = part.trim();
                        let from = start + part.len() - part.trim_start().len();
                        let place = Span {
                            start: from as u32,
                            end: (from + name.len()) as u32,
                        };
                        path.push(TypePart {
                            name: self.ident_at(name, place),
                            arguments: std::mem::take(&mut arguments),
                        });
                        end = start.saturating_sub(1);
                    }
                }
                _ => return TypeRef::Unknown,
            }
        }
        self.b.check_path(path.len());
        path.reverse();
        TypeRef::Named(path.into())
    }

    /// An array type with a number of dimensions, of which there is at least one.
    fn array(&mut self, element: TypeId, dimensions: usize) -> TypeRef {
        let mut element = element;
        // The virtual machine allows no more.
        for _ in 1..dimensions.min(255) {
            element = self.b.ty(TypeRef::Array(element));
        }
        TypeRef::Array(element)
    }

    /// The type of something that can have brackets of its own, as in `int a[]`.
    fn declared_type(&mut self, ty: Node<'_>, declarator: Node<'_>, more: usize) -> TypeId {
        let element = self.ty(ty);
        let dimensions = declarator.child_by_field_name("dimensions");
        match dimensions.map_or(0, dimension_count) + more {
            0 => element,
            dimensions => {
                let array = self.array(element, dimensions);
                self.b.ty(array)
            }
        }
    }

    fn type_parameters(&mut self, node: Node<'_>) -> Box<[TypeParameter]> {
        let Some(list) = part(node, Kind::TypeParameters) else {
            return Box::default();
        };
        let parameters = parts(list).filter(|part| kind(*part) == Kind::TypeParameter);
        let parameters = parameters.map(|parameter| {
            self.annotations_in(parameter);
            self.b.check_list(
                part(parameter, Kind::TypeBound).map_or(0, |bound| bound.children().count()),
            );
            let name = parts(parameter)
                .find(|part| matches!(kind(*part), Kind::TypeIdentifier | Kind::Identifier));
            let name = name.map_or(Ident::default(), |name| self.ident(name));
            let bounds = part(parameter, Kind::TypeBound);
            TypeParameter {
                name: self.word(name),
                bounds: bounds
                    .into_iter()
                    .flat_map(parts)
                    .map(|bound| self.ty(bound))
                    .collect(),
                ..TypeParameter::default()
            }
        });
        let parameters = parameters.collect::<Box<[_]>>();
        self.b.check_parameters(parameters.len());
        parameters
    }

    // Declarations.

    /// Reads a node if it declares something.
    fn declaration(&mut self, node: Node<'_>) -> bool {
        match kind(node) {
            Kind::ClassDeclaration
            | Kind::InterfaceDeclaration
            | Kind::EnumDeclaration
            | Kind::RecordDeclaration
            | Kind::AnnotationType => {
                self.deeper(|reader| {
                    reader.type_declaration(node);
                });
            }
            Kind::MethodDeclaration
            | Kind::Constructor
            | Kind::CompactConstructor
            | Kind::AnnotationElement => self.deeper(|reader| reader.method(node)),
            Kind::FieldDeclaration | Kind::ConstantDeclaration => {
                self.deeper(|reader| reader.fields(node));
            }
            Kind::StaticInitializer | Kind::Block => {
                self.deeper(|reader| reader.initializer(node));
            }
            _ => return false,
        }
        true
    }

    /// Whether what is declared here belongs to an interface or annotation.
    fn is_in_interface(&self) -> bool {
        match self.b.owner {
            Owner::Class(class) => matches!(
                self.b.ast.facts.classes[class.at()].kind,
                ClassKind::Interface | ClassKind::Annotation
            ),
            _ => false,
        }
    }

    fn type_declaration(&mut self, node: Node<'_>) -> ClassIndex {
        let mut flags = self.modifiers(node);
        let class_kind = match kind(node) {
            Kind::InterfaceDeclaration => ClassKind::Interface,
            Kind::EnumDeclaration => ClassKind::Enum,
            Kind::RecordDeclaration => ClassKind::Record,
            Kind::AnnotationType => ClassKind::Annotation,
            _ => ClassKind::Class,
        };
        if class_kind != ClassKind::Class || self.is_in_interface() {
            flags.add(Flags::STATIC);
        }
        if !flags.has(Flags::STATIC) && !matches!(self.b.owner, Owner::File) {
            flags.add(Flags::INNER);
        }
        let name = self.name(node);
        let class = Class {
            name: self.word(name),
            kind: class_kind,
            flags,
            ..Class::default()
        };
        let body = node.child_by_field_name("body");
        self.class(class, |reader, index| {
            let is_broken = has_error_outside(node, body);
            if is_broken {
                reader.b.broken();
            }
            reader.placed(true, |reader| {
                let parameters = match is_broken {
                    // The body can belong to the next class, which has its own.
                    true => Box::default(),
                    false => reader.type_parameters(node),
                };
                let mut supers = Vec::new();
                for list in node.children() {
                    let types = match kind(list) {
                        Kind::Superclass => {
                            supers.extend(parts(list).map(|ty| (ty, true)));
                            None
                        }
                        Kind::SuperInterfaces | Kind::ExtendsInterfaces => {
                            part(list, Kind::TypeList)
                        }
                        Kind::Permits => {
                            // They are the opposite of supertypes, and only their names matter.
                            reader.placed(false, |reader| {
                                let types = part(list, Kind::TypeList);
                                let types = types.into_iter().flat_map(parts);
                                for ty in types {
                                    let owner = reader.b.owner;
                                    let ty = reader.ty(ty);
                                    reader.b.annotation(owner, ty, Box::default());
                                }
                            });
                            None
                        }
                        _ => None,
                    };
                    supers.extend(types.into_iter().flat_map(parts).map(|ty| (ty, false)));
                }
                let supers = supers.into_iter().map(|(ty, is_called)| Super {
                    ty: reader.ty(ty),
                    is_called,
                });
                let supers = supers.collect::<Box<[_]>>();
                reader.b.check_list(supers.len());
                let class = reader.b.class_mut(index);
                class.parameters = parameters;
                class.supers = supers;
            });
            if let Some(components) = node.child_by_field_name("parameters") {
                reader.components(components);
            }
            if let Some(body) = body {
                reader.body(body);
            }
            let names = reader.lombok.members(node, reader.text);
            let made = names.into_iter().map(|(name, is_own)| Made {
                class: is_own.then_some(index),
                name,
            });
            reader.b.ast.facts.made.extend(made);
        })
    }

    /// Reads the code of a member.
    fn code(&mut self, member: MemberIndex, code: Option<Node<'_>>) {
        let broken = code.filter(|code| code.has_error());
        let is_block = |node: Node<'_>| matches!(kind(node), Kind::Block | Kind::ConstructorBody);
        if self.b.code_of.is_none()
            && broken.is_some_and(|code| {
                !is_block(code) || lexer::count_java_blocks(self.text(code)) != Some(1)
            })
        {
            // It can contain the next declarations, too.
            self.b.broken();
        }
        let around = self.b.enter_code(member);
        if broken.is_some() {
            self.b.broken();
        }
        let root = self.optional(code);
        let is_fact = false;
        self.b.member_mut(member).body = Some(Body { is_fact, root });
        self.b
            .leave_code(member, around, code.map_or(Span::NONE, span));
    }

    fn body(&mut self, body: Node<'_>) {
        for node in body.children() {
            if is_broken(node) {
                self.b.broken();
            }
            match kind(node) {
                Kind::EnumBodyDeclarations => self.body(node),
                Kind::EnumConstant => self.deeper(|reader| reader.constant(node)),
                _ => {
                    self.declaration(node);
                }
            }
        }
    }

    /// The parts of a record are fields, and parameters of its main constructor.
    fn components(&mut self, list: Node<'_>) {
        let mut values = Vec::new();
        for component in parts(list) {
            let Some((name, ty, is_vararg)) = self.parameter_parts(component) else {
                continue;
            };
            self.modifiers(component);
            let mut ty = || self.placed(true, |reader| reader.parameter_type(ty, component));
            let (field_type, value_type) = (ty(), ty());
            let name = self.word(name);
            let field = Member {
                kind: MemberKind::Field,
                name: name.clone(),
                flags: Flags(Flags::FROM_PARAMETER.0 | Flags::PRIVATE.0),
                ty: Some(field_type),
                ..Member::default()
            };
            let property = Some(self.b.member(field));
            values.push(Parameter {
                name,
                ty: Some(value_type),
                is_vararg,
                property,
                ..Parameter::default()
            });
        }
        self.b.check_list(values.len());
        let has_varargs = values.last().is_some_and(|value| value.is_vararg);
        let mut flags = Flags::PRIMARY;
        if has_varargs {
            flags.add(Flags::VARARGS);
        }
        let constructor = Member {
            kind: MemberKind::Constructor,
            flags,
            values: values.into(),
            ..Member::default()
        };
        self.b.member(constructor);
    }

    /// The name and the type of a parameter, and whether it is the rest of them.
    fn parameter_parts<'t>(&mut self, node: Node<'t>) -> Option<(Ident, Node<'t>, bool)> {
        match kind(node) {
            Kind::FormalParameter => {
                let name = self.name(node);
                Some((name, node.child_by_field_name("type")?, false))
            }
            Kind::SpreadParameter => {
                let declarator = part(node, Kind::VariableDeclarator)?;
                let ty = parts(node).find(|part| {
                    !matches!(
                        kind(*part),
                        Kind::Modifiers
                            | Kind::Annotation
                            | Kind::MarkerAnnotation
                            | Kind::VariableDeclarator
                    )
                });
                Some((self.name(declarator), ty?, true))
            }
            _ => None,
        }
    }

    fn parameter_type(&mut self, ty: Node<'_>, parameter: Node<'_>) -> TypeId {
        let is_rest = kind(parameter) == Kind::SpreadParameter;
        self.declared_type(ty, parameter, usize::from(is_rest))
    }

    fn values(&mut self, list: Node<'_>) -> Box<[Parameter]> {
        let mut values = Vec::new();
        for parameter in list.children() {
            let Some((name, ty, is_vararg)) = self.parameter_parts(parameter) else {
                continue;
            };
            self.modifiers(parameter);
            let ty = self.placed(true, |reader| reader.parameter_type(ty, parameter));
            values.push(Parameter {
                name: self.word(name),
                ty: Some(ty),
                is_vararg,
                ..Parameter::default()
            });
        }
        self.b.check_list(values.len());
        values.into()
    }

    fn method(&mut self, node: Node<'_>) {
        let mut flags = self.modifiers(node);
        self.annotations_in(node);
        let name = self.name(node);
        let is_constructor = matches!(kind(node), Kind::Constructor | Kind::CompactConstructor);
        let body = node.child_by_field_name("body");
        let body = body.or(node.child_by_field_name("value"));
        let class = match self.b.owner {
            Owner::Class(class) => self.b.ast.facts.classes.get(class.at()),
            _ => None,
        };
        // Without a type, a method looks like a constructor.
        let is_other = is_constructor && class.is_some_and(|class| class.name.name != name.name);
        let is_broken = is_other || has_error_outside(node, body);
        if is_broken {
            self.b.broken();
        }
        if self.is_in_interface() && body.is_none_or(|_| kind(node) == Kind::AnnotationElement)
            || flags.has(Flags::ABSTRACT)
        {
            flags.add(Flags::ABSTRACT);
        }
        if kind(node) == Kind::CompactConstructor {
            // The list of components has declared it already.
            let Owner::Class(class) = self.b.owner else {
                return;
            };
            let ast = &self.b.ast.facts;
            // It comes right after the fields of the components.
            let members = ast.classes[class.at()].members.iter().copied();
            let mut members = members.take(MAX_PARAMETERS + 1);
            let is_primary =
                |member: &MemberIndex| ast.members[member.at()].flags.has(Flags::PRIMARY);
            let Some(primary) = members.find(is_primary) else {
                return;
            };
            self.b.member_mut(primary).name = self.word(name);
            self.within(primary, |reader| reader.code(primary, body));
            return;
        }
        let member = Member {
            kind: match is_constructor && !is_other {
                true => MemberKind::Constructor,
                false => MemberKind::Method,
            },
            name: self.word(name),
            flags,
            ..Member::default()
        };
        self.member(member, |reader, index| {
            reader.placed(true, |reader| {
                let parameters = reader.type_parameters(node);
                let ty = node.child_by_field_name("type");
                let ty = ty.map(|ty| reader.declared_type(ty, node, 0));
                let member = reader.b.member_mut(index);
                member.with_more(|more| more.parameters = parameters);
                member.ty = ty;
            });
            if let Some(list) = node.child_by_field_name("parameters") {
                let values = reader.values(list);
                if values.last().is_some_and(|value| value.is_vararg) {
                    reader.b.flag(index, Flags::VARARGS);
                }
                let result = node.child_by_field_name("type");
                let member = reader.b.member_mut(index);
                let is_getter = !member.flags.has(Flags::STATIC)
                    && member.more().parameters.is_empty()
                    && result.is_some_and(|result| result.kind() != "void_type");
                if (is_getter || !values.is_empty())
                    && let Some(property) =
                        property_name(reader.text(node_name(node)), values.len())
                {
                    let names = vec![Name::of(&property)];
                    let member = reader.b.member_mut(index);
                    member.with_more(|more| more.other_names = names);
                }
                reader.b.member_mut(index).values = values;
            }
            if let Some(throws) = part(node, Kind::Throws) {
                reader.type_names(throws);
            }
            if is_broken {
                // The parameters and the code can belong to the next method.
                reader.b.flag(index, Flags::BROKEN);
            }
            if body.is_some() {
                reader.code(index, body);
            }
            if is_broken {
                reader.b.lose(span(node));
            }
        });
    }

    /// Types that do not matter to other files.
    fn type_names(&mut self, node: Node<'_>) {
        let owner = self.b.owner;
        self.placed(false, |reader| {
            for ty in parts(node) {
                let ty = reader.ty(ty);
                reader.b.annotation(owner, ty, Box::default());
            }
        });
    }

    fn fields(&mut self, node: Node<'_>) {
        let mut flags = self.modifiers(node);
        if self.is_in_interface() {
            flags.add(Flags::STATIC);
        }
        if let (true, Owner::Class(class)) = (flags.has(Flags::GENERATED_MEMBERS), self.b.owner) {
            self.b.class_mut(class).flags.add(Flags::GENERATED_MEMBERS);
        }
        let Some(ty) = node.child_by_field_name("type") else {
            return;
        };
        let mut others = node
            .children()
            .filter(|part| kind(*part) != Kind::VariableDeclarator);
        if others.any(|part| part.has_error()) {
            self.b.broken();
        }
        let modifiers = part(node, Kind::Modifiers);
        let is_final = modifiers.is_some_and(|all| all.children().any(|one| one.kind() == "final"));
        if !is_final && !flags.has(Flags::PRIVATE) && !self.is_in_interface() {
            flags.add(Flags::VAR);
        }
        for declarator in node.children_by_field_name("declarator") {
            let value = declarator.child_by_field_name("value");
            if has_error_outside(declarator, value) {
                self.b.broken();
            }
            let name = self.name(declarator);
            let field = Member {
                kind: MemberKind::Field,
                name: self.word(name),
                flags,
                ty: Some(self.placed(true, |reader| reader.declared_type(ty, declarator, 0))),
                ..Member::default()
            };
            self.member(field, |reader, index| {
                if value.is_some() {
                    reader.code(index, value);
                }
            });
        }
    }

    fn initializer(&mut self, node: Node<'_>) {
        let is_static = kind(node) == Kind::StaticInitializer;
        let member = Member {
            kind: MemberKind::Initializer,
            flags: if is_static {
                Flags::STATIC
            } else {
                Flags::default()
            },
            ..Member::default()
        };
        let block = if is_static {
            part(node, Kind::Block)
        } else {
            Some(node)
        };
        self.member(member, |reader, index| reader.code(index, block));
    }

    fn constant(&mut self, node: Node<'_>) {
        self.modifiers(node);
        let name = self.name(node);
        let member = Member {
            kind: MemberKind::EnumConstant,
            name: self.word(name),
            flags: Flags::STATIC,
            ..Member::default()
        };
        self.member(member, |reader, index| {
            let list = node.child_by_field_name("arguments");
            // In `A B(1) { .. }` something is missing, and `B` is not read.
            if has_error_outside(node, node.child_by_field_name("body")) {
                reader.b.broken();
            }
            let around = reader.b.enter_code(index);
            if list.is_some_and(|list| list.has_error()) {
                reader.b.broken();
            }
            let arguments = list.map(|list| reader.arguments(list));
            let construct = Construct {
                what: Constructed::This,
                outer: None,
                arguments: arguments.unwrap_or_default(),
                span: name.span,
            };
            let root = reader.b.expr(Expr::Construct(Box::new(construct)));
            let is_fact = false;
            reader.b.member_mut(index).body = Some(Body { is_fact, root });
            reader
                .b
                .leave_code(index, around, list.map_or(Span::NONE, span));
            if let Some(body) = node.child_by_field_name("body") {
                let class = reader.anonymous(body);
                let member = reader.b.member_mut(index);
                member.with_more(|more| more.constant_class = Some(class));
            }
        });
    }

    /// The supertype of an anonymous class is in the expression that makes one.
    fn anonymous(&mut self, body: Node<'_>) -> ClassIndex {
        let class = Class {
            kind: ClassKind::Anonymous,
            flags: Flags::INNER,
            ..Class::default()
        };
        self.class(class, |reader, _| reader.body(body))
    }

    // Code.

    fn optional(&mut self, node: Option<Node<'_>>) -> ExprId {
        match node {
            Some(node) => self.expr(node),
            None => self.b.expr(Expr::Missing),
        }
    }

    fn exprs<'t>(&mut self, nodes: impl IntoIterator<Item = Node<'t>>) -> Box<[ExprId]> {
        nodes.into_iter().map(|node| self.expr(node)).collect()
    }

    /// Statements in a scope of their own.
    fn statements<'t>(&mut self, nodes: impl IntoIterator<Item = Node<'t>>) -> Box<[ExprId]> {
        let previous = self.b.previous;
        let mut statements = Vec::new();
        for node in nodes {
            if node.is_named() && !node.is_extra() && !node.is_error() {
                statements.push(self.expr(node));
            }
        }
        self.b.previous = previous;
        statements.into()
    }

    fn arguments(&mut self, list: Node<'_>) -> Box<[Argument]> {
        let mut arguments = Vec::new();
        for node in list.children() {
            if node.is_named() && !node.is_extra() && !node.is_error() {
                arguments.push(Argument {
                    name: None,
                    value: self.expr(node),
                    is_spread: false,
                });
            }
        }
        arguments.into()
    }

    /// Reads an expression or statement. Long chains go to the left, so this follows them without
    /// recursion.
    /// What is behind a label. Its patterns are there for the code after it.
    fn unlabeled(&mut self, body: Node<'_>) -> Expr {
        let mut expr = Expr::Missing;
        self.deeper(|reader| expr = reader.single_expr(body));
        expr
    }

    fn expr(&mut self, node: Node<'_>) -> ExprId {
        let mut links = Vec::new();
        let mut at = node;
        loop {
            let left = match kind(at) {
                Kind::MethodInvocation | Kind::FieldAccess => at.child_by_field_name("object"),
                Kind::BinaryExpression | Kind::Instanceof => at.child_by_field_name("left"),
                Kind::ArrayAccess => at.child_by_field_name("array"),
                Kind::Parenthesized => {
                    let inner = parts(at).next();
                    if let Some(inner) = inner {
                        at = inner;
                        continue;
                    }
                    None
                }
                _ => None,
            };
            let Some(left) = left else {
                break;
            };
            links.push(at);
            at = left;
        }
        let mut found = self.deeper(|reader| Some(reader.single(at)));
        while let Some(link) = links.pop() {
            let on = match found {
                Some(on) => on,
                None => self.b.expr(Expr::Missing),
            };
            let expr = self.deeper(|reader| reader.link(link, on));
            found = Some(self.b.expr(expr));
        }
        found.unwrap_or_else(|| self.b.expr(Expr::Missing))
    }

    /// An expression that goes on to the right of another one.
    fn link(&mut self, node: Node<'_>, on: ExprId) -> Expr {
        match kind(node) {
            Kind::MethodInvocation => {
                let is_super = part(node, Kind::Super).is_some_and(|part| {
                    let object = node.child_by_field_name("object");
                    object != Some(part)
                });
                let on = if is_super { self.outer_super(on) } else { on };
                self.call(node, Some(on))
            }
            Kind::FieldAccess => {
                let on = match part(node, Kind::Super) {
                    Some(part) if node.child_by_field_name("object") != Some(part) => {
                        self.outer_super(on)
                    }
                    _ => on,
                };
                match node.child_by_field_name("field") {
                    Some(field) if kind(field) == Kind::This => {
                        let label = self.label_of(on);
                        Expr::This(label)
                    }
                    Some(field) => Expr::Field {
                        is_safe: false,
                        on,
                        name: self.ident(field),
                    },
                    None => Expr::Unknown(Box::new([on])),
                }
            }
            Kind::BinaryExpression => {
                let operator = node.child_by_field_name("operator");
                let right = self.optional(node.child_by_field_name("right"));
                let Some(sign) = operator else {
                    return Expr::Unknown(Box::new([on, right]));
                };
                let operator = match sign.kind() {
                    "+" => Operator::Add,
                    "-" => Operator::Subtract,
                    "*" => Operator::Multiply,
                    "/" => Operator::Divide,
                    "%" => Operator::Remainder,
                    "&&" => Operator::And,
                    "||" => Operator::Or,
                    "==" | "!=" => Operator::Equal,
                    "<" | "<=" | ">" | ">=" => Operator::Less,
                    "<<" | ">>" | ">>>" => Operator::Shift,
                    _ => Operator::Bits,
                };
                Expr::Binary {
                    operator,
                    left: on,
                    right,
                    span: span(sign),
                }
            }
            Kind::Instanceof => {
                let pattern = match node.child_by_field_name("pattern") {
                    Some(pattern) => self.pattern(pattern),
                    None => match (node.child_by_field_name("right"), node) {
                        (Some(ty), node) => {
                            let ty = self.ty(ty);
                            match node.child_by_field_name("name") {
                                Some(name) => Pattern::Name {
                                    name: self.ident(name),
                                    ty: Some(ty),
                                },
                                None => Pattern::Type(ty),
                            }
                        }
                        _ => Pattern::Any,
                    },
                };
                Expr::Is {
                    on,
                    pattern,
                    is_negated: false,
                }
            }
            Kind::ArrayAccess => {
                let index = self.optional(node.child_by_field_name("index"));
                Expr::Index {
                    on,
                    arguments: Box::new([index]),
                    span: Span::NONE,
                }
            }
            _ => Expr::Unknown(Box::new([on])),
        }
    }

    /// The name before `.this`.
    fn label_of(&self, on: ExprId) -> Option<Ident> {
        let is_fact = self.b.is_fact;
        let code = self.b.ast.code(Body { is_fact, root: on });
        match code.exprs.get(on.at()) {
            Some(Expr::Name(name) | Expr::Field { name, .. }) => Some(*name),
            _ => None,
        }
    }

    /// `Outer.super`.
    fn outer_super(&mut self, on: ExprId) -> ExprId {
        let label = self.label_of(on);
        self.b.expr(Expr::Super { ty: None, label })
    }

    fn type_arguments(&mut self, node: Node<'_>) -> Box<[TypeId]> {
        let list = part(node, Kind::TypeArguments);
        let types = list.into_iter().flat_map(parts).map(|ty| self.ty(ty));
        types.collect()
    }

    fn call(&mut self, node: Node<'_>, on: Option<ExprId>) -> Expr {
        if let (None, Some(name)) = (on, node.child_by_field_name("name"))
            && matches!(self.text(name), "super" | "this")
        {
            // One that a repair made a call.
            return self.construct(node, name, None);
        }
        let call = Call {
            is_safe: false,
            on,
            types: self.type_arguments(node),
            name: self.name(node),
            arguments: match node.child_by_field_name("arguments") {
                Some(list) => self.arguments(list),
                None => Box::default(),
            },
            has_trailing: false,
        };
        Expr::Call(Box::new(call))
    }

    /// `this(..)` or `super(..)`.
    fn construct(&mut self, node: Node<'_>, word: Node<'_>, outer: Option<ExprId>) -> Expr {
        let arguments = node.child_by_field_name("arguments");
        let arguments = arguments.map(|list| self.arguments(list));
        Expr::Construct(Box::new(Construct {
            what: match self.text(word) {
                "super" => Constructed::Super,
                _ => Constructed::This,
            },
            outer,
            arguments: arguments.unwrap_or_default(),
            span: span(word),
        }))
    }

    fn single(&mut self, node: Node<'_>) -> ExprId {
        let expr = self.single_expr(node);
        self.b.expr(expr)
    }

    fn single_expr(&mut self, node: Node<'_>) -> Expr {
        let integer = |text: &str| match text.ends_with(['l', 'L']) {
            true => Primitive::Long,
            false => Primitive::Int,
        };
        let float = |text: &str| match text.ends_with(['f', 'F']) {
            true => Primitive::Float,
            false => Primitive::Double,
        };
        let literal = |primitive| Expr::Literal(Literal::Primitive(primitive));
        match kind(node) {
            Kind::DecimalInteger | Kind::HexInteger | Kind::OctalInteger | Kind::BinaryInteger => {
                literal(integer(self.text(node)))
            }
            Kind::DecimalFloat | Kind::HexFloat => literal(float(self.text(node))),
            Kind::True => Expr::Literal(Literal::Boolean(true)),
            Kind::False => Expr::Literal(Literal::Boolean(false)),
            Kind::Character => literal(Primitive::Char),
            Kind::String => Expr::Literal(Literal::Text),
            Kind::Null => Expr::Literal(Literal::Null),
            Kind::Identifier => Expr::Name(self.ident(node)),
            Kind::ScopedIdentifier => self.scoped_name(node),
            Kind::This => Expr::This(None),
            Kind::Super => Expr::Super {
                ty: None,
                label: None,
            },
            Kind::MethodInvocation => self.call(node, None),
            Kind::ObjectCreation => self.creation(node),
            Kind::ArrayCreation => {
                let ty = node.child_by_field_name("type");
                let dimensions = parts(node).map(|part| match kind(part) {
                    Kind::Dimensions => dimension_count(part),
                    Kind::DimensionsExpression => 1,
                    _ => 0,
                });
                let dimensions = dimensions.sum::<usize>().max(1);
                let ty = match ty {
                    Some(ty) => self.ty(ty),
                    None => self.b.ty(TypeRef::Unknown),
                };
                let ty = self.array(ty, dimensions);
                let ty = self.b.ty(ty);
                let mut exprs = Vec::new();
                for part in parts(node) {
                    match kind(part) {
                        Kind::DimensionsExpression => exprs.extend(self.exprs(parts(part))),
                        Kind::ArrayInitializer => exprs.push(self.expr(part)),
                        _ => {}
                    }
                }
                Expr::NewArray {
                    ty,
                    parts: exprs.into(),
                }
            }
            Kind::ArrayInitializer | Kind::ElementArray => Expr::List(self.exprs(parts(node))),
            Kind::Annotation | Kind::MarkerAnnotation => {
                self.annotation(node);
                Expr::Missing
            }
            Kind::Lambda => self.lambda(node),
            Kind::MethodReference => self.reference(node),
            Kind::ClassLiteral => match parts(node).next() {
                Some(ty) => {
                    let ty = self.ty(ty);
                    let ty = self.b.expr(Expr::Type(ty));
                    Expr::ClassOf(ty)
                }
                None => Expr::Missing,
            },
            Kind::Unary => {
                let operator = node.child_by_field_name("operator");
                let on = self.optional(node.child_by_field_name("operand"));
                Expr::Unary {
                    operator: match operator.map(|operator| operator.kind()) {
                        Some("!") => Operator::Not,
                        Some("-") => Operator::Minus,
                        _ => Operator::Plus,
                    },
                    on,
                    span: Span::NONE,
                }
            }
            Kind::Update => {
                let on = parts(node).next();
                Expr::Unary {
                    operator: Operator::Increment,
                    on: self.optional(on),
                    span: Span::NONE,
                }
            }
            Kind::Assignment => {
                let left = self.optional(node.child_by_field_name("left"));
                let right = self.optional(node.child_by_field_name("right"));
                let sign = node.child_by_field_name("operator");
                let operator = match sign.map(|sign| sign.kind()) {
                    None | Some("=") => None,
                    Some("+=") => Some(Operator::Add),
                    Some(_) => Some(Operator::Bits),
                };
                Expr::Assign {
                    operator,
                    left,
                    right,
                    span: Span::NONE,
                }
            }
            Kind::Ternary => {
                let condition = self.optional(node.child_by_field_name("condition"));
                let then = self.optional(node.child_by_field_name("consequence"));
                let otherwise = self.optional(node.child_by_field_name("alternative"));
                Expr::If(Box::new(If {
                    branches: Box::new([(condition, then)]),
                    otherwise: Some(otherwise),
                }))
            }
            Kind::Cast => {
                let types = node.children_by_field_name("type");
                let types = types.map(|ty| self.ty(ty)).collect::<Box<[_]>>();
                let ty = match types.len() {
                    1 => types[0],
                    _ => self.b.ty(TypeRef::All(types)),
                };
                let on = self.optional(node.child_by_field_name("value"));
                Expr::Cast {
                    on,
                    ty,
                    is_safe: false,
                }
            }
            Kind::SwitchExpression => self.switch(node),
            Kind::ExpressionStatement => match parts(node).next() {
                Some(inner) => {
                    let inner = self.expr(inner);
                    Expr::Sequence(Box::new([inner]))
                }
                None => Expr::Missing,
            },
            Kind::Block | Kind::ConstructorBody => Expr::Block(self.statements(node.children())),
            Kind::ExplicitConstructor => {
                let outer = node.child_by_field_name("object");
                let outer = outer.map(|outer| self.expr(outer));
                match node.child_by_field_name("constructor") {
                    Some(constructor) => self.construct(node, constructor, outer),
                    None => Expr::Missing,
                }
            }
            Kind::LocalVariable => {
                self.modifiers(node);
                let Some(ty) = node.child_by_field_name("type") else {
                    return Expr::Missing;
                };
                let declarators = node.children_by_field_name("declarator");
                let variables = declarators.map(|declarator| {
                    let name = self.name(declarator);
                    let ty = self.variable_type(ty, declarator);
                    let value = declarator.child_by_field_name("value");
                    let value = value.map(|value| self.expr(value));
                    self.b.expr(Expr::Variable(Box::new(Variable {
                        pattern: Pattern::Name { name, ty },
                        value,
                        is_delegated: false,
                        is_fixed: false,
                    })))
                });
                Expr::Sequence(variables.collect())
            }
            Kind::ClassDeclaration
            | Kind::InterfaceDeclaration
            | Kind::EnumDeclaration
            | Kind::RecordDeclaration
            | Kind::AnnotationType => {
                let class = self.type_declaration(node);
                self.b.previous = Some(class);
                Expr::Class(class)
            }
            Kind::If => self.if_statement(node),
            Kind::While | Kind::Do => {
                let is_after = kind(node) == Kind::Do;
                let condition = node.child_by_field_name("condition");
                let is_endless = condition.is_some_and(|node| self.is_true(node));
                let body = node.child_by_field_name("body");
                self.enter_loop();
                let condition = self.optional(condition);
                let body = self.optional(body);
                Expr::While {
                    condition,
                    body,
                    is_after,
                    exit: self.breaks.leave_loop(is_endless),
                }
            }
            Kind::For => {
                let fields = |name: &'static str| {
                    let nodes = node.children_by_field_name(name);
                    nodes.filter(|node| node.is_named())
                };
                self.enter_loop();
                let start = self.exprs(fields("init"));
                let condition = fields("condition").next();
                let is_endless = condition.is_none_or(|node| self.is_true(node));
                let condition = condition.map(|condition| self.expr(condition));
                let update = self.exprs(fields("update"));
                let body = self.optional(fields("body").next());
                Expr::For(Box::new(For {
                    start,
                    condition,
                    update,
                    body,
                    exit: self.breaks.leave_loop(is_endless),
                }))
            }
            Kind::EnhancedFor => {
                self.enter_loop();
                self.modifiers(node);
                let values = self.optional(node.child_by_field_name("value"));
                let ty = node.child_by_field_name("type");
                let ty = ty.and_then(|ty| self.variable_type(ty, node));
                let name = self.name(node);
                let body = self.optional(node.child_by_field_name("body"));
                self.breaks.leave();
                Expr::ForEach(Box::new(ForEach {
                    pattern: Pattern::Name { name, ty },
                    values,
                    body,
                }))
            }
            Kind::Try | Kind::TryWithResources => self.try_statement(node),
            Kind::Return => {
                let value = parts(node).next();
                Expr::Return {
                    value: value.map(|value| self.expr(value)),
                    label: None,
                }
            }
            Kind::Throw => Expr::Throw(self.optional(parts(node).next())),
            Kind::Yield => Expr::Yield(self.optional(parts(node).next())),
            Kind::Break => {
                let label = parts(node).next();
                self.breaks.jump(label.map(|label| self.text(label)));
                Expr::Jump
            }
            Kind::Continue => Expr::Jump,
            Kind::Labeled => {
                let mut nodes = parts(node);
                let (Some(label), Some(body)) = (nodes.next(), nodes.next()) else {
                    return Expr::Missing;
                };
                let label = Some(self.text(label));
                if let Kind::While | Kind::Do | Kind::For | Kind::EnhancedFor = kind(body) {
                    self.label = label;
                    return self.unlabeled(body);
                }
                self.breaks.enter(label, false);
                let body = self.unlabeled(body);
                match self.breaks.leave() {
                    true => Expr::Reached(self.b.expr(body)),
                    false => body,
                }
            }
            Kind::Synchronized => {
                let nodes = parts(node);
                Expr::Sequence(self.exprs(nodes))
            }
            Kind::Error => Expr::Missing,
            Kind::ArrayType
            | Kind::GenericType
            | Kind::ScopedType
            | Kind::TypeIdentifier
            | Kind::IntegralType
            | Kind::FloatType
            | Kind::BooleanType => Expr::Type(self.ty(node)),
            _ if node.is_named() => Expr::Unknown(self.exprs(parts(node))),
            _ => Expr::Missing,
        }
    }

    /// The type of a variable, or `None` for `var`.
    fn variable_type(&mut self, ty: Node<'_>, declarator: Node<'_>) -> Option<TypeId> {
        let is_var = kind(ty) == Kind::TypeIdentifier && self.text(ty) == "var";
        (!is_var).then(|| self.declared_type(ty, declarator, 0))
    }

    /// `a.b.c` where the grammar knows that it is a name.
    fn scoped_name(&mut self, node: Node<'_>) -> Expr {
        let path = self.path(node);
        let mut names = path.iter();
        let mut expr = names
            .next()
            .map_or(Expr::Missing, |first| Expr::Name(*first));
        for name in names {
            let on = self.b.expr(expr);
            expr = Expr::Field {
                on,
                name: *name,
                is_safe: false,
            };
        }
        expr
    }

    fn creation(&mut self, node: Node<'_>) -> Expr {
        self.annotations_in(node);
        let ty = node.child_by_field_name("type");
        let is_outer = |part: &Node<'_>| {
            Some(*part) != ty
                && node.children().next() == Some(*part)
                && part.is_named()
                && kind(*part) != Kind::TypeArguments
        };
        let outer = parts(node).find(is_outer);
        let outer = outer.map(|outer| self.expr(outer));
        let ty = match ty {
            Some(ty) => self.ty(ty),
            None => self.b.ty(TypeRef::Unknown),
        };
        let arguments = node.child_by_field_name("arguments");
        let arguments = arguments.map(|list| self.arguments(list));
        let body = part(node, Kind::ClassBody);
        let class = body.and_then(|body| {
            self.deeper(|reader| {
                let class = reader.anonymous(body);
                // The class names its supertype too, so that others can see it.
                let written = node.child_by_field_name("type")?;
                let ty = reader.placed(true, |reader| reader.ty(written));
                reader.b.class_mut(class).supers = Box::new([Super {
                    ty,
                    is_called: true,
                }]);
                Some(class)
            })
        });
        Expr::New(Box::new(New {
            outer,
            ty,
            arguments: arguments.unwrap_or_default(),
            class,
        }))
    }

    fn lambda(&mut self, node: Node<'_>) -> Expr {
        let mut parameters = Vec::new();
        if let Some(list) = node.child_by_field_name("parameters") {
            match kind(list) {
                Kind::FormalParameters => {
                    for parameter in parts(list) {
                        let Some((name, ty, _)) = self.parameter_parts(parameter) else {
                            continue;
                        };
                        self.modifiers(parameter);
                        let is_var = kind(ty) == Kind::TypeIdentifier && self.text(ty) == "var";
                        let ty = (!is_var).then(|| self.parameter_type(ty, parameter));
                        parameters.push(Pattern::Name { name, ty });
                    }
                }
                Kind::InferredParameters => {
                    for name in parts(list) {
                        let name = self.ident(name);
                        parameters.push(Pattern::Name { name, ty: None });
                    }
                }
                _ => {
                    let name = self.ident(list);
                    parameters.push(Pattern::Name { name, ty: None });
                }
            }
        }
        Expr::Lambda(Box::new(Lambda {
            parameters: parameters.into(),
            has_parameters: true,
            body: self.optional(node.child_by_field_name("body")),
            function: None,
        }))
    }

    fn reference(&mut self, node: Node<'_>) -> Expr {
        let mut nodes = parts(node);
        let on = nodes.next().map(|on| self.expr(on));
        let name = nodes.find(|node| kind(*node) == Kind::Identifier);
        Expr::Reference {
            on,
            name: name.map(|name| self.ident(name)),
            is_for_null: false,
        }
    }

    fn pattern(&mut self, node: Node<'_>) -> Pattern {
        self.deeper(|reader| reader.pattern_inside(node))
    }

    fn pattern_inside(&mut self, node: Node<'_>) -> Pattern {
        match kind(node) {
            Kind::Pattern => match parts(node).next() {
                Some(inner) => self.pattern(inner),
                None => Pattern::Any,
            },
            Kind::TypePattern | Kind::RecordComponent => {
                self.modifiers(node);
                let mut nodes = parts(node).filter(|part| {
                    !matches!(
                        kind(*part),
                        Kind::Modifiers | Kind::Annotation | Kind::MarkerAnnotation
                    )
                });
                let (Some(ty), name) = (nodes.next(), nodes.next()) else {
                    return Pattern::Any;
                };
                let written = self.variable_type(ty, node);
                match name {
                    Some(name) if kind(name) == Kind::Identifier => Pattern::Name {
                        name: self.ident(name),
                        ty: written,
                    },
                    _ => written.map_or(Pattern::Any, Pattern::Type),
                }
            }
            Kind::RecordPattern => {
                let mut nodes = parts(node);
                let Some(ty) = nodes.next() else {
                    return Pattern::Any;
                };
                let ty = self.ty(ty);
                let body = nodes.find(|part| kind(*part) == Kind::RecordPatternBody);
                let components = body.into_iter().flat_map(parts);
                Pattern::Record {
                    ty,
                    parts: components.map(|part| self.pattern(part)).collect(),
                }
            }
            _ => Pattern::Any,
        }
    }

    /// Whether `_` follows a type.
    fn is_unnamed(&self, node: Node<'_>) -> bool {
        let rest = self.text.get(node.end_byte()..).unwrap_or_default();
        let rest = rest.trim_start().strip_prefix('_');
        rest.is_some_and(|rest| !rest.starts_with(lexer::is_name_part))
    }

    fn switch(&mut self, node: Node<'_>) -> Expr {
        let subject = self.optional(node.child_by_field_name("condition"));
        let mut entries = Vec::new();
        let previous = self.b.previous;
        self.breaks.enter(None, true);
        let body = node.child_by_field_name("body");
        for group in body.into_iter().flat_map(|body| body.children()) {
            let is_rule = kind(group) == Kind::SwitchRule;
            if !is_rule && kind(group) != Kind::SwitchGroup {
                continue;
            }
            let mut conditions = Vec::new();
            let mut guard = None;
            let mut nodes = Vec::new();
            for part in group.children() {
                match kind(part) {
                    Kind::SwitchLabel => {
                        for value in parts(part) {
                            match kind(value) {
                                Kind::Pattern => conditions.push(Condition::Matches {
                                    pattern: self.pattern(value),
                                    is_negated: false,
                                }),
                                Kind::Guard => {
                                    let condition = parts(value).next();
                                    guard = condition.map(|condition| self.expr(condition));
                                }
                                Kind::Identifier if self.text(value) == "default" => {}
                                // One of several patterns.
                                Kind::Identifier | Kind::FieldAccess if self.is_unnamed(value) => {
                                    conditions.push(Condition::Matches {
                                        pattern: Pattern::Type(self.ty(value)),
                                        is_negated: false,
                                    });
                                }
                                _ => conditions.push(Condition::Value(self.expr(value))),
                            }
                        }
                    }
                    Kind::Error => {}
                    _ if part.is_named() && !part.is_extra() => nodes.push(part),
                    _ => {}
                }
            }
            let body = match (is_rule, nodes.first()) {
                (true, Some(only)) => self.expr(*only),
                (true, None) => self.b.expr(Expr::Missing),
                (false, _) => {
                    // All groups share one scope.
                    let statements = nodes.into_iter().map(|node| self.expr(node));
                    let statements = statements.collect();
                    self.b.expr(Expr::Sequence(statements))
                }
            };
            entries.push(Entry {
                conditions: conditions.into(),
                guard,
                body,
                falls_through: !is_rule,
            });
        }
        self.b.previous = previous;
        let when = Expr::When(Box::new(When {
            subject: Some(subject),
            variable: None,
            entries: entries.into(),
        }));
        match self.breaks.leave() {
            true => Expr::Reached(self.b.expr(when)),
            false => when,
        }
    }

    fn enter_loop(&mut self) {
        let label = self.label.take();
        self.breaks.enter(label, true);
    }

    /// Whether a condition is `true`, with or without parentheses.
    fn is_true(&self, node: Node<'_>) -> bool {
        let text = self.text(node).trim();
        let inner = text
            .strip_prefix('(')
            .and_then(|text| text.strip_suffix(')'));
        inner.unwrap_or(text).trim() == "true"
    }

    fn if_statement(&mut self, node: Node<'_>) -> Expr {
        let mut branches = Vec::new();
        let mut at = Some(node);
        let mut otherwise = None;
        while let Some(node) = at.take() {
            let condition = self.optional(node.child_by_field_name("condition"));
            let then = self.optional(node.child_by_field_name("consequence"));
            branches.push((condition, then));
            match node.child_by_field_name("alternative") {
                Some(next) if kind(next) == Kind::If => at = Some(next),
                Some(last) => otherwise = Some(self.expr(last)),
                None => {}
            }
        }
        Expr::If(Box::new(If {
            branches: branches.into(),
            otherwise,
        }))
    }

    fn try_statement(&mut self, node: Node<'_>) -> Expr {
        let mut resources = Vec::new();
        let list = node.child_by_field_name("resources");
        for resource in list.into_iter().flat_map(parts) {
            if kind(resource) != Kind::Resource {
                continue;
            }
            self.modifiers(resource);
            match node_type(resource) {
                Some(ty) => {
                    let name = self.name(resource);
                    let ty = self.variable_type(ty, resource);
                    let value = resource.child_by_field_name("value");
                    let value = value.map(|value| self.expr(value));
                    resources.push(self.b.expr(Expr::Variable(Box::new(Variable {
                        pattern: Pattern::Name { name, ty },
                        value,
                        is_delegated: false,
                        is_fixed: false,
                    }))));
                }
                None => resources.extend(self.exprs(parts(resource))),
            }
        }
        let body = self.optional(node.child_by_field_name("body"));
        let mut catches = Vec::new();
        let mut finally = None;
        for clause in parts(node) {
            match kind(clause) {
                Kind::CatchClause => {
                    let Some(parameter) = part(clause, Kind::CatchParameter) else {
                        continue;
                    };
                    self.modifiers(parameter);
                    let types = part(parameter, Kind::CatchType);
                    let types = types.into_iter().flat_map(parts);
                    let types = types.map(|ty| self.ty(ty)).collect();
                    catches.push(Catch {
                        name: self.name(parameter),
                        types,
                        body: self.optional(clause.child_by_field_name("body")),
                    });
                }
                Kind::Finally => {
                    let block = part(clause, Kind::Block);
                    finally = Some(self.optional(block));
                }
                _ => {}
            }
        }
        Expr::Try(Box::new(Try {
            resources: resources.into(),
            body,
            catches: catches.into(),
            finally,
        }))
    }
}

/// Whether something is wrong right here, and not only somewhere in it.
fn is_broken(node: Node<'_>) -> bool {
    node.is_error() || node.is_missing()
}

/// Whether something in a declaration is wrong that does not belong to its code.
fn has_error_outside(node: Node<'_>, code: Option<Node<'_>>) -> bool {
    let mut parts = node.children().filter(|part| Some(*part) != code);
    node.has_error() && parts.any(|part| part.has_error())
}

fn node_name(node: Node<'_>) -> Node<'_> {
    node.child_by_field_name("name").unwrap_or(node)
}

/// The property that Kotlin sees in a getter or setter.
pub(crate) fn property_name(method: &str, values: usize) -> Option<String> {
    let rest = match (values, method.strip_prefix("is")) {
        (0, Some(rest)) if !rest.starts_with(|first: char| first.is_ascii_lowercase()) => {
            return (!rest.is_empty()).then(|| method.to_owned());
        }
        (0, _) => method.strip_prefix("get")?,
        (1, _) => method.strip_prefix("set")?,
        _ => return None,
    };
    // `getURLPath` is `urlPath`: all capitals but the one that starts the next word.
    let capitals = rest.chars().take_while(char::is_ascii_uppercase).count();
    let lowered = match capitals {
        0 => return None,
        1 => 1,
        count if count == rest.len() => count,
        count => count - 1,
    };
    Some(rest[..lowered].to_ascii_lowercase() + &rest[lowered..])
}

fn node_type(node: Node<'_>) -> Option<Node<'_>> {
    node.child_by_field_name("type")
}

/// How many pairs of brackets there are.
fn dimension_count(node: Node<'_>) -> usize {
    let brackets = node.children().filter(|child| child.kind() == "[");
    brackets.count()
}
