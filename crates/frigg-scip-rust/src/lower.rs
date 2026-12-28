//! Turns parse trees into the syntax of [`crate::ast`].

use frigg_syntax::Node;
use smallvec::SmallVec;

use crate::ast::{
    Argument, Ast, Field as FieldItem, FileItems, GenericParameter, Generics, Import, Intern, Item,
    ItemData, ItemIndex, List, Name, ParameterKind, Part, Path, PathId, Segment, SelfKind, Shape,
    Span, Type, TypeId, Variant, Visibility,
};
use crate::cfg::Removal;
use crate::syntax::{Field, Kind, NodeExt};
use crate::tokens::{Origin, Snippet, Token, TokenKind, inside, split_tokens, tokenize};

/// Reads types and paths of one text.
pub(crate) struct Lower<'a, N> {
    pub text: &'a str,
    pub origin: &'a Origin,
    pub ast: &'a mut Ast,
    pub names: &'a mut N,
}

/// A path while its parts are collected.
#[derive(Default)]
struct PathParts {
    is_global: bool,
    own: Option<TypeId>,
    through: Option<PathId>,
    segments: SmallVec<[Segment; 4]>,
}

/// More type parameters are left out. Their numbers have to fit into 16 bits, together with those of
/// the trait or impl around.
const MAX_PARAMETERS: usize = 1 << 14;

/// The length of an array, if it is written as a number.
pub(crate) fn array_length(text: &str, node: Node<'_>) -> Option<u32> {
    if node.k() != Kind::IntegerLiteral {
        return None;
    }
    let digits = node.text(text).replace('_', "");
    let digits = digits.strip_suffix("usize").unwrap_or(&digits);
    match digits.get(..2) {
        Some("0x") => u32::from_str_radix(&digits[2..], 16).ok(),
        Some("0o") => u32::from_str_radix(&digits[2..], 8).ok(),
        Some("0b") => u32::from_str_radix(&digits[2..], 2).ok(),
        _ => digits.parse().ok(),
    }
}

impl<N: Intern> Lower<'_, N> {
    pub(crate) fn span(&self, node: Node<'_>) -> Span {
        self.origin.span(node.place())
    }

    pub(crate) fn name(&mut self, node: Node<'_>) -> Name {
        let text = node.text(self.text);
        self.names.intern(text.strip_prefix("r#").unwrap_or(text))
    }

    /// A path in any position, or `None` if the node is not one.
    pub(crate) fn path(&mut self, node: Node<'_>) -> Option<PathId> {
        let mut parts = PathParts::default();
        self.collect(node, &mut parts)?;
        Some(self.finish(parts))
    }

    fn finish(&mut self, parts: PathParts) -> PathId {
        let segments = List::of(&mut self.ast.segments, parts.segments);
        self.ast.add_path(Path {
            is_global: parts.is_global,
            own: parts.own,
            through: parts.through,
            segments,
        })
    }

    fn collect(&mut self, node: Node<'_>, parts: &mut PathParts) -> Option<()> {
        match node.k() {
            Kind::Identifier
            | Kind::TypeIdentifier
            | Kind::FieldIdentifier
            | Kind::PrimitiveType
            | Kind::SelfValue
            | Kind::Super
            | Kind::Crate => {
                parts.segments.push(Segment {
                    name: self.name(node),
                    span: self.span(node),
                    arguments: List::default(),
                    has_arguments: false,
                });
            }
            Kind::ScopedIdentifier | Kind::ScopedTypeIdentifier => {
                match node.field(Field::Path) {
                    Some(path) => self.collect(path, parts)?,
                    None => parts.is_global = true,
                }
                self.collect(node.field(Field::Name)?, parts)?;
            }
            Kind::GenericType
            | Kind::GenericTypeWithTurbofish
            | Kind::GenericFunction
            | Kind::GenericPattern => {
                let inner = node
                    .field(Field::Type)
                    .or_else(|| node.field(Field::Function))
                    .or_else(|| node.parts().first().copied())?;
                self.collect(inner, parts)?;
                let arguments = self.arguments(node.field(Field::TypeArguments)?);
                let last = parts.segments.last_mut()?;
                last.arguments = arguments;
                last.has_arguments = true;
            }
            Kind::BracketedType => {
                let inner = *node.parts().first()?;
                if inner.k() == Kind::QualifiedType {
                    parts.own = Some(self.ty(inner.field(Field::Type)?));
                    parts.through = self.path(inner.field(Field::Alias)?);
                } else {
                    parts.own = Some(self.ty(inner));
                }
            }
            Kind::FunctionType => {
                // `Fn(A) -> B` stands for `Fn<(A,), Output = B>`.
                self.collect(node.field(Field::Trait)?, parts)?;
                let inputs = self.parameter_types(node.field(Field::Parameters)?);
                let output = match node.field(Field::ReturnType) {
                    Some(output) => self.ty(output),
                    None => self.unit(),
                };
                let inputs = List::of(&mut self.ast.type_lists, inputs);
                let inputs = self.ast.add_type(Type::Tuple(inputs));
                let output = Argument::Binding(Name::OUTPUT, Span::NONE, output);
                let last = parts.segments.last_mut()?;
                last.arguments =
                    List::of(&mut self.ast.arguments, [Argument::Type(inputs), output]);
                last.has_arguments = true;
            }
            Kind::HigherRankedBound => self.collect(node.field(Field::Type)?, parts)?,
            Kind::TupleType => match node.parts()[..] {
                [only] => self.collect(only, parts)?,
                _ => return None,
            },
            _ => return None,
        }
        Some(())
    }

    fn unit(&mut self) -> TypeId {
        self.ast.add_type(Type::Tuple(List::default()))
    }

    pub(crate) fn arguments(&mut self, node: Node<'_>) -> List {
        let mut arguments = SmallVec::<[Argument; 4]>::new();
        for part in node.parts() {
            let argument = match part.k() {
                Kind::Lifetime => continue,
                Kind::TypeBinding => {
                    let (Some(name), Some(bound)) =
                        (part.field(Field::Name), part.field(Field::Type))
                    else {
                        continue;
                    };
                    let bound = self.ty(bound);
                    Argument::Binding(self.name(name), self.span(name), bound)
                }
                Kind::TraitBounds => {
                    // The bounds follow the name that they belong to.
                    let bounds = self.bounds(part);
                    if let Some(Argument::Type(ty)) = arguments.pop()
                        && let Type::Path(path) = self.ast.types[ty as usize]
                        && let [.., last] = self.ast.segments(path)
                    {
                        arguments.push(Argument::Bounded(last.name, last.span, bounds));
                    }
                    continue;
                }
                Kind::Block
                | Kind::IntegerLiteral
                | Kind::BooleanLiteral
                | Kind::CharLiteral
                | Kind::StringLiteral
                | Kind::NegativeLiteral
                | Kind::FloatLiteral => Argument::Constant,
                _ => Argument::Type(self.ty(part)),
            };
            arguments.push(argument);
        }
        List::of(&mut self.ast.arguments, arguments)
    }

    /// The traits in `: A + B`, or in the type after `dyn` or `impl`.
    pub(crate) fn bounds(&mut self, node: Node<'_>) -> List {
        let mut paths = SmallVec::<[PathId; 4]>::new();
        self.collect_bounds(node, &mut paths);
        List::of(&mut self.ast.bounds, paths)
    }

    fn collect_bounds(&mut self, node: Node<'_>, paths: &mut SmallVec<[PathId; 4]>) {
        match node.k() {
            Kind::TraitBounds | Kind::BoundedType => {
                for part in node.parts() {
                    self.collect_bounds(part, paths);
                }
            }
            Kind::DynamicType | Kind::AbstractType => {
                if let Some(bound) = node.field(Field::Trait) {
                    self.collect_bounds(bound, paths);
                }
            }
            Kind::RemovedBound | Kind::Lifetime | Kind::UseBounds => {}
            _ => paths.extend(self.path(node)),
        }
    }

    pub(crate) fn ty(&mut self, node: Node<'_>) -> TypeId {
        let written = self.read_type(node).unwrap_or(Type::Unknown);
        self.ast.add_type(written)
    }

    fn read_type(&mut self, node: Node<'_>) -> Option<Type> {
        Some(match node.k() {
            Kind::ReferenceType => {
                let is_mutable = node.part(Kind::MutableSpecifier).is_some();
                Type::Ref(is_mutable, self.ty(node.field(Field::Type)?))
            }
            Kind::PointerType => {
                let is_mutable = node.part(Kind::MutableSpecifier).is_some();
                Type::Pointer(is_mutable, self.ty(node.field(Field::Type)?))
            }
            Kind::ArrayType => {
                let element = self.ty(node.field(Field::Element)?);
                match node.field(Field::Length) {
                    Some(length) => Type::Array(element, array_length(self.text, length)),
                    None => Type::Slice(element),
                }
            }
            Kind::UnitType => Type::Tuple(List::default()),
            Kind::TupleType => {
                let parts = node.parts();
                if let [only] = parts[..]
                    && !node.has_token(",")
                {
                    return self.read_type(only);
                }
                let parts = parts.into_iter().map(|part| self.ty(part));
                let parts = parts.collect::<SmallVec<[TypeId; 4]>>();
                Type::Tuple(List::of(&mut self.ast.type_lists, parts))
            }
            Kind::FunctionType if node.field(Field::Trait).is_none() => {
                let mut parts = self.parameter_types(node.field(Field::Parameters)?);
                parts.push(match node.field(Field::ReturnType) {
                    Some(output) => self.ty(output),
                    None => self.unit(),
                });
                Type::Function(List::of(&mut self.ast.type_lists, parts))
            }
            Kind::DynamicType => Type::Dyn(self.bounds(node)),
            Kind::AbstractType => Type::Impl(self.bounds(node)),
            Kind::BoundedType => {
                // `dyn A + B` is read as `(dyn A) + B`.
                let mut first = node;
                while first.k() == Kind::BoundedType {
                    first = *first.parts().first()?;
                }
                let bounds = self.bounds(node);
                match first.k() {
                    Kind::AbstractType => Type::Impl(bounds),
                    _ => Type::Dyn(bounds),
                }
            }
            Kind::NeverType => Type::Never,
            _ => {
                if node.text(self.text) == "_" {
                    return None;
                }
                Type::Path(self.path(node)?)
            }
        })
    }

    /// Types of parameters, without `self`.
    fn parameter_types(&mut self, parameters: Node<'_>) -> SmallVec<[TypeId; 4]> {
        let mut types = SmallVec::new();
        for parameter in parameters.parts() {
            let written = match parameter.k() {
                Kind::Parameter => parameter.field(Field::Type),
                kind if has_parameter_type(kind) => Some(parameter),
                _ => continue,
            };
            types.push(match written {
                Some(written) => self.ty(written),
                None => self.ast.add_type(Type::Unknown),
            });
        }
        types
    }

    pub(crate) fn generics(&mut self, node: Node<'_>) -> Generics {
        let mut parameters = Vec::new();
        let mut predicates = Vec::new();
        let written = node.field(Field::TypeParameters);
        for part in written.map(|written| written.parts()).unwrap_or_default() {
            let kind = match part.k() {
                Kind::TypeParameter => ParameterKind::Type,
                Kind::ConstParameter => ParameterKind::Const,
                _ => continue,
            };
            let Some(name) = part.field(Field::Name) else {
                continue;
            };
            if parameters.len() == MAX_PARAMETERS {
                break;
            }
            let bounds = part.field(Field::Bounds);
            parameters.push(GenericParameter {
                name: self.name(name),
                span: self.span(name),
                kind,
                bounds: bounds.map(|bounds| self.bounds(bounds)).unwrap_or_default(),
                default: part
                    .field(Field::DefaultType)
                    .map(|default| self.ty(default)),
            });
        }
        let clauses = node.children();
        for clause in clauses.filter(|part| part.k() == Kind::WhereClause) {
            for predicate in clause.parts() {
                let (Some(left), Some(bounds)) =
                    (predicate.field(Field::Left), predicate.field(Field::Bounds))
                else {
                    continue;
                };
                let left = match left.k() {
                    Kind::Lifetime => continue,
                    Kind::HigherRankedBound => match left.field(Field::Type) {
                        Some(inner) => self.ty(inner),
                        None => continue,
                    },
                    _ => self.ty(left),
                };
                predicates.push((left, self.bounds(bounds)));
            }
        }
        Generics {
            parameters: parameters.into(),
            predicates: predicates.into(),
        }
    }

    pub(crate) fn snippet(&self, node: Node<'_>) -> Snippet {
        let origin = match self.origin {
            Origin::Offset(offset) => Origin::Offset(offset + node.start_byte() as i64),
            Origin::Tokens(places) => {
                let (start, end) = (node.start_byte() as u32, node.end_byte() as u32);
                let first = places.partition_point(|(at, _)| *at < start);
                let last = places.partition_point(|(at, _)| *at < end);
                let places = places[first..last].iter();
                Origin::Tokens(places.map(|(at, span)| (at - start, *span)).collect())
            }
        };
        Snippet {
            text: node.text(self.text).into(),
            origin,
        }
    }

    /// The names that a `use` tree brings in.
    pub(crate) fn imports(&mut self, tree: Node<'_>) -> Vec<Import> {
        let mut imports = Vec::new();
        self.collect_imports(tree, &PathParts::default(), &mut imports);
        imports
    }

    fn collect_imports(&mut self, tree: Node<'_>, prefix: &PathParts, imports: &mut Vec<Import>) {
        let mut parts = PathParts {
            is_global: prefix.is_global,
            own: None,
            through: None,
            segments: prefix.segments.clone(),
        };
        match tree.k() {
            Kind::UseList => {
                for part in tree.parts() {
                    self.collect_imports(part, prefix, imports);
                }
            }
            Kind::ScopedUseList => {
                match tree.field(Field::Path) {
                    Some(path) => drop(self.collect(path, &mut parts)),
                    None => parts.is_global = true,
                }
                if let Some(list) = tree.field(Field::List) {
                    self.collect_imports(list, &parts, imports);
                }
            }
            Kind::UseWildcard => {
                match tree.parts().first() {
                    Some(path) => drop(self.collect(*path, &mut parts)),
                    None => parts.is_global |= tree.has_token("::"),
                }
                let path = self.finish(parts);
                imports.push(Import {
                    path,
                    name: Name::NONE,
                    alias: Span::NONE,
                    is_glob: true,
                });
            }
            Kind::UseAsClause => {
                let (Some(path), Some(alias)) = (tree.field(Field::Path), tree.field(Field::Alias))
                else {
                    return;
                };
                let alias = (self.name(alias), self.span(alias));
                self.add_import(path, parts, Some(alias), imports);
            }
            _ => self.add_import(tree, parts, None, imports),
        }
    }

    fn add_import(
        &mut self,
        path: Node<'_>,
        mut parts: PathParts,
        alias: Option<(Name, Span)>,
        imports: &mut Vec<Import>,
    ) {
        // In a list, `self` is the path in front of the list.
        let is_prefix = path.k() == Kind::SelfValue && !parts.segments.is_empty();
        if !is_prefix && self.collect(path, &mut parts).is_none() {
            return;
        }
        let Some(last) = parts.segments.last() else {
            return;
        };
        let (name, alias) = alias.unwrap_or((last.name, Span::NONE));
        let path = self.finish(parts);
        imports.push(Import {
            path,
            name,
            alias,
            is_glob: false,
        });
    }

    pub(crate) fn visibility(&mut self, node: Node<'_>) -> Visibility {
        let modifier = node.part(Kind::VisibilityModifier);
        modifier.map_or(Visibility::Private, |modifier| {
            self.read_visibility(modifier)
        })
    }

    fn read_visibility(&mut self, modifier: Node<'_>) -> Visibility {
        let text = modifier.text(self.text);
        let inside = text.split_once('(').map(|(_, inside)| inside.trim_start());
        match inside {
            None if text == "crate" => Visibility::Crate,
            None => Visibility::Public,
            Some(inside) if inside.starts_with("self") => Visibility::Private,
            Some(inside) if inside.starts_with("super") => Visibility::Super,
            Some(inside) if inside.starts_with("in") => {
                let path = modifier.parts().last().and_then(|path| self.path(*path));
                path.map_or(Visibility::Crate, Visibility::In)
            }
            Some(_) => Visibility::Crate,
        }
    }
}

/// Whether a part of a list of parameters has a type.
fn has_parameter_type(kind: Kind) -> bool {
    !matches!(
        kind,
        Kind::SelfParameter | Kind::VariadicParameter | Kind::AttributeItem
    )
}

/// What the attributes in front of an item say.
#[derive(Default)]
struct Attributes {
    cfg: String,
    paths: Vec<(Box<str>, Box<str>)>,
    derives: Vec<PathId>,
    conditions: Vec<(Part, Box<str>)>,
    is_macro_use: bool,
    is_macro_export: bool,
    /// `#[proc_macro]` and its variants, with the name that a derive macro gets.
    proc_macro: Option<Name>,
    has_unknown: bool,
}

/// Reads the declarations of a text.
pub(crate) fn read_items(root: Node<'_>, text: &str, origin: &Origin) -> FileItems {
    let mut file = FileItems::default();
    let mut reader = ItemReader {
        lower: Lower {
            text,
            origin,
            ast: &mut file.ast,
            names: &mut file.names,
        },
        items: &mut file.items,
        mentioned: &mut file.mentioned,
        file_cfg: String::new(),
    };
    reader.read(root, None, None);
    let cfg = std::mem::take(&mut reader.file_cfg);
    file.cfg = (!cfg.is_empty()).then(|| cfg.into());
    file.mentioned.sort_unstable();
    file.mentioned.dedup();
    file
}

struct ItemReader<'a> {
    lower: Lower<'a, crate::ast::Names>,
    items: &'a mut Vec<Item>,
    mentioned: &'a mut Vec<Name>,
    file_cfg: String,
}

/// Whether an attribute belongs to the language, to a tool or to a well-known derive macro. Others
/// can be macros that add code.
pub(crate) fn is_plain_attribute(name: &str) -> bool {
    matches!(
        name,
        "allow"
            | "warn"
            | "deny"
            | "expect"
            | "forbid"
            | "cfg"
            | "cfg_attr"
            | "doc"
            | "inline"
            | "cold"
            | "repr"
            | "must_use"
            | "derive"
            | "deprecated"
            | "feature"
            | "path"
            | "serde"
            | "non_exhaustive"
            | "should_panic"
            | "ignore"
            | "link"
            | "target_feature"
            | "rustfmt"
            | "clippy"
            | "test"
            | "bench"
            | "no_mangle"
            | "export_name"
            | "link_name"
            | "link_section"
            | "track_caller"
            | "used"
            | "unsafe"
            | "default"
            | "macro_use"
            | "macro_export"
            | "proc_macro"
            | "proc_macro_derive"
            | "proc_macro_attribute"
            | "global_allocator"
            | "panic_handler"
            | "automatically_derived"
    ) || name.starts_with("rustfmt::")
        || name.starts_with("clippy::")
        || name.starts_with("diagnostic::")
}

/// A condition as text on one line and without comments.
fn condition_text(tokens: &[Token<'_>]) -> String {
    let texts = tokens.iter().map(|token| token.text);
    texts.collect::<Vec<_>>().join(" ")
}

/// The condition in an attribute `#[cfg(..)]`.
pub(crate) fn condition(node: Node<'_>, text: &str) -> Option<String> {
    let attribute = node.part(Kind::Attribute)?;
    let is_cfg = attribute.parts().first()?.text(text) == "cfg";
    let arguments = attribute.field(Field::Arguments).filter(|_| is_cfg)?;
    let tokens = tokenize(arguments.text(text), &Origin::Offset(0));
    Some(condition_text(inside(&tokens)))
}

/// Parts of a list with the conditions of the attributes in front of them.
fn conditional_parts<'t>(list: Node<'t>, text: &str) -> Vec<(Node<'t>, String)> {
    let mut parts = Vec::new();
    let mut conditions = String::new();
    for part in list.parts() {
        match part.k() {
            Kind::AttributeItem => {
                if let Some(condition) = condition(part, text) {
                    conditions.push_str(&condition);
                    conditions.push('\n');
                }
            }
            // It belongs to the type after it.
            Kind::VisibilityModifier => parts.push((part, String::new())),
            _ => parts.push((part, std::mem::take(&mut conditions))),
        }
    }
    parts
}

/// The content of a string literal without escapes.
fn unquote(text: &str) -> &str {
    let start = text.find('"').map_or(0, |at| at + 1);
    let end = text.rfind('"').unwrap_or(text.len());
    text.get(start..end).unwrap_or("")
}

pub(crate) fn is_declaration(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::ConstItem
            | Kind::MacroDefinition
            | Kind::ModItem
            | Kind::ForeignMod
            | Kind::StructItem
            | Kind::UnionItem
            | Kind::EnumItem
            | Kind::TypeItem
            | Kind::FunctionItem
            | Kind::FunctionSignature
            | Kind::ImplItem
            | Kind::TraitItem
            | Kind::UseDeclaration
            | Kind::ExternCrate
            | Kind::StaticItem
    )
}

/// The macro call that a statement of a block consists of, if it declares items like
/// `thread_local! { static A: u8 = 1; }` does. As the last part of a block it is a value.
pub(crate) fn item_call(statement: Node<'_>, is_last: bool) -> Option<Node<'_>> {
    let (call, is_value) = match statement.k() {
        Kind::ExpressionStatement => (*statement.parts().first()?, false),
        _ => (statement, is_last),
    };
    if is_value || call.k() != Kind::MacroInvocation {
        return None;
    }
    let arguments = call.part(Kind::TokenTree)?;
    let keywords = ["static", "struct", "enum", "fn", "impl", "trait", "mod"];
    keywords
        .iter()
        .any(|keyword| arguments.has_token(keyword))
        .then_some(call)
}

impl ItemReader<'_> {
    /// Reads the items directly inside `container`.
    fn read(&mut self, container: Node<'_>, parent: Option<ItemIndex>, owner: Option<ItemIndex>) {
        let mut attributes = Attributes::default();
        let parts = container.parts();
        let last = parts.last().copied();
        for node in parts {
            let mut node = node;
            if container.k() == Kind::Block {
                match item_call(node, Some(node) == last) {
                    Some(call) => node = call,
                    None if node.k() == Kind::MacroInvocation => continue,
                    None => {}
                }
            }
            match node.k() {
                Kind::AttributeItem => self.read_attribute(node, &mut attributes),
                Kind::InnerAttribute => {
                    if parent.is_none() {
                        let mut inner = Attributes::default();
                        self.read_attribute(node, &mut inner);
                        self.file_cfg.push_str(&inner.cfg);
                    }
                }
                Kind::ForeignMod => {
                    if let Some(body) = node.field(Field::Body) {
                        self.read(body, parent, owner);
                    }
                    attributes = Attributes::default();
                }
                _ => {
                    self.read_item(node, std::mem::take(&mut attributes), parent, owner);
                }
            }
        }
    }

    fn read_attribute(&mut self, node: Node<'_>, attributes: &mut Attributes) {
        let Some(attribute) = node.part(Kind::Attribute) else {
            return;
        };
        let Some(name) = attribute.parts().first().copied() else {
            return;
        };
        let name = name.text(self.lower.text);
        let has_meaning = matches!(
            name,
            "cfg"
                | "cfg_attr"
                | "path"
                | "derive"
                | "macro_use"
                | "macro_export"
                | "proc_macro"
                | "proc_macro_attribute"
                | "proc_macro_derive"
        );
        if !has_meaning && is_plain_attribute(name) {
            return;
        }
        let snippet = self.lower.snippet(attribute);
        let tokens = tokenize(&snippet.text, &snippet.origin);
        self.read_meta(&tokens, None, attributes);
    }

    /// Reads `name`, `name = value` or `name(arguments)`. `condition` is from `cfg_attr` around it.
    fn read_meta(
        &mut self,
        meta: &[Token<'_>],
        condition: Option<&str>,
        attributes: &mut Attributes,
    ) {
        let is_name = |token: &&Token<'_>| token.kind == TokenKind::Ident || token.is("::");
        let name = meta.iter().take_while(is_name).map(|token| token.text);
        let name = name.collect::<String>();
        let rest = &meta[meta.iter().take_while(is_name).count()..];
        match &*name {
            "cfg" => {
                let written = condition_text(inside(rest));
                match condition {
                    Some(condition) => {
                        let line = format!("any(not({condition}), {written})\n");
                        attributes.cfg.push_str(&line);
                    }
                    None => attributes.cfg.extend([&*written, "\n"]),
                }
            }
            "cfg_attr" => {
                let parts = split_tokens(inside(rest), ",");
                // Attributes that are nested any deeper would only take time.
                if let (Some((first, metas)), None) = (parts.split_first(), condition) {
                    let condition = condition_text(first);
                    for meta in metas {
                        self.read_meta(meta, Some(&condition), attributes);
                    }
                }
            }
            "path" => {
                if let Some(value) = rest.iter().find(|token| token.kind == TokenKind::Literal) {
                    let condition = condition.unwrap_or("all()").into();
                    let path = unquote(value.text).into();
                    attributes.paths.push((condition, path));
                }
            }
            "macro_use" => attributes.is_macro_use = true,
            "macro_export" => attributes.is_macro_export = true,
            "proc_macro" | "proc_macro_attribute" => attributes.proc_macro = Some(Name::NONE),
            "proc_macro_derive" => {
                let name = inside(rest).first().map_or("", |name| name.text);
                attributes.proc_macro = Some(self.ident(name));
            }
            "derive" => {
                for path in split_tokens(inside(rest), ",") {
                    if let Some(condition) = condition {
                        let part = Part::Derive(attributes.derives.len() as u32);
                        attributes.conditions.push((part, condition.into()));
                    }
                    let path = self.token_path(path);
                    attributes.derives.push(path);
                }
            }
            name if is_plain_attribute(name) => {}
            _ => {
                match condition {
                    Some(condition) => {
                        let condition = (Part::Attribute, condition.into());
                        attributes.conditions.push(condition);
                    }
                    None => attributes.has_unknown = true,
                }
                for token in rest.iter().filter(|token| token.kind == TokenKind::Ident) {
                    let name = self.ident(token.text);
                    self.mentioned.push(name);
                }
            }
        }
    }

    fn ident(&mut self, text: &str) -> Name {
        let text = text.strip_prefix("r#").unwrap_or(text);
        self.lower.names.intern(text)
    }

    /// A path without arguments.
    fn token_path(&mut self, tokens: &[Token<'_>]) -> PathId {
        let names = tokens.iter().filter(|token| token.kind == TokenKind::Ident);
        let segments = names.map(|token| Segment {
            name: self.ident(token.text),
            span: token.span,
            arguments: List::default(),
            has_arguments: false,
        });
        let segments = segments.collect::<Vec<_>>();
        let segments = List::of(&mut self.lower.ast.segments, segments);
        self.lower.ast.add_path(Path {
            is_global: tokens.first().is_some_and(|token| token.is("::")),
            segments,
            ..Path::default()
        })
    }

    fn read_item(
        &mut self,
        node: Node<'_>,
        attributes: Attributes,
        parent: Option<ItemIndex>,
        owner: Option<ItemIndex>,
    ) {
        // `name!(..);` is a statement around the call.
        let is_item_call = node.k() == Kind::MacroInvocation;
        let node = match node.k() {
            Kind::ExpressionStatement => match node.parts().first() {
                Some(call) if call.k() == Kind::MacroInvocation => *call,
                _ => return self.find_blocks(node, &attributes.cfg, parent, owner),
            },
            _ => node,
        };
        let is_in_block = parent
            .is_some_and(|parent| matches!(self.items[parent as usize].data, ItemData::Block));
        let name_node = node.field(Field::Name);
        let mut derives = attributes.derives.into_boxed_slice();
        let mut conditions = attributes.conditions;
        let mut body = None;
        let data = match node.k() {
            Kind::ModItem => {
                body = node.field(Field::Body);
                ItemData::Module {
                    is_inline: body.is_some(),
                    paths: attributes.paths.into(),
                }
            }
            Kind::StructItem | Kind::UnionItem => {
                let (shape, fields) =
                    self.fields(node.field(Field::Body), &Part::Field, &mut conditions);
                ItemData::Struct {
                    shape,
                    fields,
                    derives: std::mem::take(&mut derives),
                }
            }
            Kind::EnumItem => {
                let body = node.field(Field::Body);
                let parts = body.map(|body| conditional_parts(body, self.lower.text));
                let mut variants = Vec::new();
                for (variant, condition) in parts.unwrap_or_default() {
                    let Some(name) = variant.field(Field::Name) else {
                        continue;
                    };
                    let number = variants.len() as u32;
                    if !condition.is_empty() {
                        conditions.push((Part::Variant(number), condition.into()));
                    }
                    let part = |field| Part::VariantField(number, field);
                    let (shape, fields) =
                        self.fields(variant.field(Field::Body), &part, &mut conditions);
                    variants.push(Variant {
                        name: self.lower.name(name),
                        span: self.lower.span(name),
                        shape,
                        fields,
                        removal: Removal::KEPT,
                    });
                }
                ItemData::Enum {
                    variants: variants.into(),
                    derives: std::mem::take(&mut derives),
                }
            }
            Kind::TraitItem => {
                body = node.field(Field::Body);
                ItemData::Trait
            }
            Kind::ImplItem => {
                body = node.field(Field::Body);
                let implemented = node.field(Field::Trait);
                let Some(ty) = node.field(Field::Type) else {
                    return;
                };
                ItemData::Impl {
                    implemented: implemented.and_then(|path| self.lower.path(path)),
                    ty: self.lower.ty(ty),
                    is_negative: node.has_token("!"),
                }
            }
            Kind::FunctionItem | Kind::FunctionSignature => self.function(node, &mut conditions),
            Kind::ConstItem => match node.field(Field::Type) {
                Some(ty) => ItemData::Const(self.lower.ty(ty)),
                None => return,
            },
            Kind::StaticItem => match node.field(Field::Type) {
                Some(ty) => ItemData::Static(self.lower.ty(ty)),
                None => return,
            },
            Kind::TypeItem | Kind::AssociatedType => ItemData::Alias {
                ty: node.field(Field::Type).map(|ty| self.lower.ty(ty)),
                bounds: match node.field(Field::Bounds) {
                    Some(bounds) => self.lower.bounds(bounds),
                    None => List::default(),
                },
            },
            Kind::UseDeclaration => match node.field(Field::Argument) {
                Some(tree) => ItemData::Use(self.lower.imports(tree).into()),
                None => return,
            },
            Kind::ExternCrate => match name_node {
                Some(name) => ItemData::ExternCrate {
                    name: self.lower.name(name),
                },
                None => return,
            },
            Kind::MacroDefinition if !node.text(self.lower.text).starts_with("macro_rules!") => {
                ItemData::Macro
            }
            Kind::MacroDefinition => {
                let mut snippet = self.lower.snippet(node);
                // The rules start with the delimiter after the name.
                let name_end = name_node.map_or(0, |name| name.end_byte() - node.start_byte());
                let open = snippet.text[name_end..].find(['(', '[', '{']);
                let open = name_end + open.unwrap_or(0);
                snippet.origin = match snippet.origin {
                    Origin::Offset(offset) => Origin::Offset(offset + open as i64),
                    Origin::Tokens(places) => Origin::Tokens(
                        places
                            .iter()
                            .filter(|(at, _)| *at as usize >= open)
                            .map(|(at, span)| (at - open as u32, *span))
                            .collect(),
                    ),
                };
                snippet.text = snippet.text[open..].into();
                ItemData::MacroRules {
                    rules: snippet,
                    is_exported: attributes.is_macro_export,
                }
            }
            // In a block a call is an expression. The body looks at it.
            Kind::MacroInvocation if !is_in_block || is_item_call => {
                let path = node.field(Field::Macro);
                let (Some(path), Some(arguments)) = (
                    path.and_then(|path| self.lower.path(path)),
                    node.part(Kind::TokenTree),
                ) else {
                    return;
                };
                ItemData::MacroCall {
                    path,
                    arguments: self.lower.snippet(arguments),
                }
            }
            _ => return self.find_blocks(node, &attributes.cfg, parent, owner),
        };
        let mut generics = self.lower.generics(node);
        if node.k() == Kind::TraitItem
            && let Some(bounds) = node.field(Field::Bounds)
        {
            let own = self.self_type();
            let bounds = self.lower.bounds(bounds);
            let mut predicates = generics.predicates.into_vec();
            predicates.insert(0, (own, bounds));
            generics.predicates = predicates.into();
        }
        let named = node.field(Field::Alias).or(name_node);
        let macro_name = match attributes.proc_macro {
            Some(Name::NONE) => named.map_or(Name::NONE, |name| self.lower.name(name)),
            other => other.unwrap_or(Name::NONE),
        };
        let visibility = self.lower.visibility(node);
        let index = self.items.len() as ItemIndex;
        self.items.push(Item {
            name: named.map_or(Name::NONE, |name| self.lower.name(name)),
            span: match named {
                Some(name) => self.lower.span(name),
                None => self.keyword(node),
            },
            place: node.place(),
            parent,
            owner,
            visibility,
            cfg: (!attributes.cfg.is_empty()).then(|| attributes.cfg.into()),
            conditions: conditions.into(),
            is_macro_use: attributes.is_macro_use,
            has_unknown_attribute: attributes.has_unknown,
            macro_name,
            generics,
            data,
        });
        match node.k() {
            Kind::ModItem | Kind::TraitItem | Kind::ImplItem => {
                if let Some(body) = body {
                    self.read(body, Some(index), owner);
                }
            }
            Kind::FunctionItem | Kind::ConstItem | Kind::StaticItem => {
                let value = node.field(Field::Body).or_else(|| node.field(Field::Value));
                if let Some(value) = value {
                    let scope = self.scope_around(parent);
                    self.find_blocks(value, "", scope, Some(index));
                }
            }
            _ => {}
        }
    }

    /// Items in a body do not see the trait or impl around it, only its module or block.
    fn scope_around(&self, mut parent: Option<ItemIndex>) -> Option<ItemIndex> {
        while let Some(index) = parent {
            match self.items[index as usize].data {
                ItemData::Trait | ItemData::Impl { .. } => {
                    parent = self.items[index as usize].parent;
                }
                _ => break,
            }
        }
        parent
    }

    fn self_type(&mut self) -> TypeId {
        let segment = Segment {
            name: Name::SELF_TYPE,
            span: Span::NONE,
            arguments: List::default(),
            has_arguments: false,
        };
        let segments = List::of(&mut self.lower.ast.segments, [segment]);
        let path = self.lower.ast.add_path(Path {
            segments,
            ..Path::default()
        });
        self.lower.ast.add_type(Type::Path(path))
    }

    /// The first token that is not an attribute or modifier: `impl`, `use` or the name of a macro.
    fn keyword(&self, node: Node<'_>) -> Span {
        let mut children = node.children();
        let keyword = children.find(|child| {
            matches!(child.kind(), "impl" | "use" | "extern") || child.k() == Kind::Identifier
        });
        self.lower.span(keyword.unwrap_or(node))
    }

    fn fields(
        &mut self,
        body: Option<Node<'_>>,
        part_of: &dyn Fn(u32) -> Part,
        conditions: &mut Vec<(Part, Box<str>)>,
    ) -> (Shape, Box<[FieldItem]>) {
        let Some(body) = body else {
            return (Shape::Unit, Box::default());
        };
        let is_named = body.k() == Kind::FieldDeclarationList;
        let mut fields = Vec::new();
        let mut visibility = Visibility::Private;
        for (part, condition) in conditional_parts(body, self.lower.text) {
            if part.k() == Kind::VisibilityModifier {
                visibility = self.lower.read_visibility(part);
                continue;
            }
            let field = if is_named {
                let (Some(name), Some(ty)) = (part.field(Field::Name), part.field(Field::Type))
                else {
                    continue;
                };
                FieldItem {
                    name: self.lower.name(name),
                    span: self.lower.span(name),
                    ty: self.lower.ty(ty),
                    visibility: self.lower.visibility(part),
                    removal: Removal::KEPT,
                }
            } else {
                FieldItem {
                    name: self.lower.names.intern(&fields.len().to_string()),
                    span: Span::NONE,
                    ty: self.lower.ty(part),
                    visibility: std::mem::replace(&mut visibility, Visibility::Private),
                    removal: Removal::KEPT,
                }
            };
            if !condition.is_empty() {
                conditions.push((part_of(fields.len() as u32), condition.into()));
            }
            fields.push(field);
        }
        let shape = if is_named { Shape::Named } else { Shape::Tuple };
        (shape, fields.into())
    }

    fn function(&mut self, node: Node<'_>, conditions: &mut Vec<(Part, Box<str>)>) -> ItemData {
        let mut receiver = SelfKind::None;
        let mut parameters = SmallVec::new();
        if let Some(list) = node.field(Field::Parameters) {
            parameters = self.lower.parameter_types(list);
            let typed = conditional_parts(list, self.lower.text).into_iter();
            let typed = typed.filter(|(part, _)| has_parameter_type(part.k()));
            for (number, (_, condition)) in (0..).zip(typed) {
                if !condition.is_empty() {
                    conditions.push((Part::Parameter(number), condition.into()));
                }
            }
            let first = list
                .parts()
                .into_iter()
                .find(|part| part.k() != Kind::AttributeItem);
            if let Some(first) = first {
                receiver = match first.k() {
                    Kind::SelfParameter => {
                        let is_mutable = first.part(Kind::MutableSpecifier).is_some();
                        match first.has_token("&") {
                            true if is_mutable => SelfKind::RefMut,
                            true => SelfKind::Ref,
                            false => SelfKind::Value,
                        }
                    }
                    Kind::Parameter
                        if first
                            .field(Field::Pattern)
                            .is_some_and(|pattern| pattern.k() == Kind::SelfValue) =>
                    {
                        SelfKind::Typed
                    }
                    _ => SelfKind::None,
                };
            }
        }
        let modifiers = node.part(Kind::FunctionModifiers);
        ItemData::Function {
            receiver,
            parameters: parameters.into_vec().into(),
            result: node
                .field(Field::ReturnType)
                .map(|result| self.lower.ty(result)),
            is_async: modifiers.is_some_and(|modifiers| modifiers.has_token("async")),
            has_body: node.k() == Kind::FunctionItem,
        }
    }

    /// Looks for blocks with declarations of their own inside an expression. `cfg` has the
    /// conditions of the statement around it.
    fn find_blocks(
        &mut self,
        node: Node<'_>,
        cfg: &str,
        parent: Option<ItemIndex>,
        owner: Option<ItemIndex>,
    ) {
        if node.k() == Kind::Block {
            let parts = node.parts();
            let last = parts.last().copied();
            let declares = |part: &Node<'_>| {
                is_declaration(part.k()) || item_call(*part, Some(*part) == last).is_some()
            };
            if parts.iter().any(declares) {
                let index = self.items.len() as ItemIndex;
                self.items.push(Item {
                    name: Name::NONE,
                    span: self.lower.span(node),
                    place: node.place(),
                    parent,
                    owner,
                    visibility: Visibility::Private,
                    cfg: (!cfg.is_empty()).then(|| cfg.into()),
                    conditions: Box::default(),
                    is_macro_use: false,
                    has_unknown_attribute: false,
                    macro_name: Name::NONE,
                    generics: Generics::default(),
                    data: ItemData::Block,
                });
                return self.read(node, Some(index), owner);
            }
        }
        for part in node.parts() {
            if !matches!(
                part.k(),
                Kind::TokenTree | Kind::StringLiteral | Kind::AttributeItem
            ) {
                self.find_blocks(part, cfg, parent, owner);
            }
        }
    }
}
