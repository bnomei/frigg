//! What a name in Goose source refers to, judged by its place in the syntax tree.
//!
//! The rules are those of the language specification (§7.5 and §11.1): a local hides a function
//! inside a function, which hides what the namespace declares, which hides what is outside of all
//! namespaces. `x.f(a)` looks in the namespace of the type of `x` first. The type is only known
//! where the source writes it, so a call on another value can mean every function of its name.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::rc::Rc;

use frigg_syntax::Node;

use crate::indexer::{SymbolDefinition, SymbolKind};
use crate::languages::registry::{SymbolLanguage, parser_for_language};

use super::imports::GooseImports;
use super::namespace_of;
use super::scopes::{Scopes, Shared, TypeSource, parts};

const TYPES: &[SymbolKind] = &[SymbolKind::Struct, SymbolKind::Enum, SymbolKind::TypeAlias];
const ALIASES: &[SymbolKind] = &[SymbolKind::TypeAlias];
const VARIABLES: &[SymbolKind] = &[SymbolKind::Const, SymbolKind::Static];
const FUNCTIONS: &[SymbolKind] = &[SymbolKind::Function];

/// How far the type of a value is followed through `let a = b`, parentheses, indexes and the like.
/// It keeps deep nesting from using up the stack.
const MAX_STEPS: usize = 32;

/// The symbols of a repository, and the indexes that tell which of them have a name.
#[derive(Clone, Copy)]
pub(crate) struct GooseSymbols<'a> {
    pub(crate) symbols: &'a [SymbolDefinition],
    pub(crate) indices_by_name: &'a BTreeMap<String, Vec<usize>>,
    pub(crate) full_names: &'a [Option<Box<str>>],
    pub(crate) imports: &'a GooseImports,
}

/// What a name can refer to, as far as its own file tells. A call comes with its arguments.
#[derive(Debug, PartialEq, Eq, Hash)]
enum Mention<'a> {
    Namespace(&'a str),
    /// Functions inside a function, by the starts of their declarations.
    Nested(Shared<usize>, Option<Arguments<'a>>),
    Type(Name<'a>),
    /// A variant of the enum with this name.
    VariantOf(Name<'a>),
    /// A name in a pattern: a constant, or a variant of an enum that has all of `variants`.
    Pattern {
        constant: Name<'a>,
        variants: Shared<&'a str>,
        /// Type of the value that is matched.
        value: Type<'a>,
    },
    Call(Name<'a>, Arguments<'a>),
    /// `x.f(a)`, with `x` as the first argument.
    Method(Name<'a>, Arguments<'a>),
    Value(Name<'a>),
}

/// A name and the namespaces to look for it, in order. The empty one stands for names outside of
/// all namespaces.
#[derive(Debug, PartialEq, Eq, Hash)]
struct Name<'a> {
    name: &'a str,
    namespaces: Vec<&'a str>,
}

/// What a call writes: values and functions in parentheses and in a block after them, and how many
/// types in front.
#[derive(Debug, PartialEq, Eq, Hash)]
struct Arguments<'a> {
    values: Vec<Type<'a>>,
    types: usize,
}

/// The type of a value or parameter. References and optional values stand for their target.
#[derive(Debug, PartialEq, Eq, Hash)]
enum Type<'a> {
    /// A struct or enum, and the variant for a type such as `Shape.Circle`.
    Named(Name<'a>, &'a str),
    Array(Box<Self>),
    BuiltIn(BuiltIn),
    /// That of a constant, variable or function that another file can declare.
    OfValue(Name<'a>),
    Unknown,
}

/// Types that no namespace declares, as far as overloads need to tell them apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum BuiltIn {
    Bool,
    Number,
    Function,
}

/// The parameters of a function, with type names that mean the same in every file.
struct Signature {
    parameters: Vec<ResolvedType>,
    required: usize,
    type_parameters: usize,
    /// Type parameters that only a function or a written type can stand for, as no value has them.
    without_value: usize,
}

#[derive(Debug, PartialEq, Eq)]
enum ResolvedType {
    /// Full name of a struct or enum, and a variant or nothing.
    Named(String, String),
    Array(Box<Self>),
    BuiltIn(BuiltIn),
    Unknown,
}

/// The mentions of one symbol.
pub(crate) struct GooseReferences<'a> {
    lookup: Lookup<'a>,
    target: usize,
    /// The target comes first.
    overloads: Overloads,
}

impl<'a> GooseReferences<'a> {
    pub(crate) fn new(
        symbols: GooseSymbols<'a>,
        target: usize,
        read_source: impl Fn(&Path) -> Option<String>,
    ) -> Self {
        let symbol = &symbols.symbols[target];
        let lookup = Lookup::new(symbols, symbols.imports.sharing_program_with(&symbol.path));
        let same_name = lookup.named(&symbol.name).collect();
        let mut overloads = lookup.overloads(same_name, read_source);
        overloads.sort_by_key(|(function, _)| *function != target);
        Self {
            lookup,
            target,
            overloads,
        }
    }

    /// Offsets in the source of the file at `path` that refer to the symbol.
    pub(crate) fn offsets_in(&self, path: &Path, source: &str) -> HashSet<usize> {
        if !self.lookup.files.contains(path) {
            return HashSet::new();
        }
        let name = self.lookup.symbols.symbols[self.target].name.as_str();
        with_file(source, |file| {
            // Most mentions in a file say the same.
            let mut is_meant = HashMap::new();
            file.root
                .descendants()
                .filter(|node| node.kind() == "identifier" && file.text(*node) == name)
                .filter(|node| {
                    file.mention(*node).is_some_and(|mention| {
                        *is_meant
                            .entry(mention)
                            .or_insert_with_key(|mention| self.is_meant(mention, path))
                    })
                })
                .map(|node| node.start_byte())
                .collect()
        })
        .unwrap_or_default()
    }

    fn is_meant(&self, mention: &Mention<'_>, path: &Path) -> bool {
        self.lookup.can_mean(mention, path, self.target)
            && self
                .lookup
                .fitting(mention, path, &self.overloads)
                .next()
                .is_none_or(|first| first == self.target)
    }
}

/// The symbol that the name at `offset` refers to. Locals and fields refer to none.
pub(crate) fn goose_symbol_at(
    symbols: GooseSymbols<'_>,
    path: &Path,
    source: &str,
    offset: usize,
    read_source: impl Fn(&Path) -> Option<String>,
) -> Option<usize> {
    with_file(source, |file| {
        let node = file
            .root
            .descendants()
            .find(|node| node.kind() == "identifier" && node.byte_range().contains(&offset))?;
        let mention = file.mention(node)?;
        let name = match mention {
            // The source can use an alias of it.
            Mention::Namespace(name) => name,
            _ => file.text(node),
        };
        // Another file of the program can import what this one does not.
        [
            symbols.imports.imported_by(path),
            symbols.imports.sharing_program_with(path),
        ]
        .into_iter()
        .find_map(|files| {
            let lookup = Lookup::new(symbols, files);
            let mut targets = lookup
                .named(name)
                .filter(|target| lookup.can_mean(&mention, path, *target))
                .collect::<Vec<_>>();
            let overloads = lookup.overloads(targets.clone(), &read_source);
            let fitting = lookup
                .fitting(&mention, path, &overloads)
                .collect::<Vec<_>>();
            if !fitting.is_empty() {
                targets = fitting;
            }
            let is_elsewhere = |target: &usize| symbols.symbols[*target].path != path;
            targets.into_iter().min_by_key(is_elsewhere)
        })
    })
    .flatten()
}

/// The symbols that the files of one or more programs declare.
struct Lookup<'a> {
    symbols: GooseSymbols<'a>,
    files: HashSet<&'a Path>,
    kinds_by_name: RefCell<HashMap<&'a str, Rc<Kinds<'a>>>>,
}

/// The kinds of declaration that each full name with the same last part has.
type Kinds<'a> = HashMap<&'a str, Vec<SymbolKind>>;

/// Functions with one name, and what a call has to pass to each.
type Overloads = Vec<(usize, Signature)>;

impl<'a> Lookup<'a> {
    fn new(symbols: GooseSymbols<'a>, files: HashSet<&'a Path>) -> Self {
        Self {
            symbols,
            files,
            kinds_by_name: RefCell::default(),
        }
    }

    fn named(&self, name: &str) -> impl Iterator<Item = usize> {
        self.symbols
            .indices_by_name
            .get(name)
            .into_iter()
            .flatten()
            .copied()
            .filter(|index| {
                let path = self.symbols.symbols[*index].path.as_path();
                self.files.contains(path)
            })
    }

    /// Thousands of functions can have one name, so this reads them once.
    fn kinds(&self, name: &str) -> Option<Rc<Kinds<'a>>> {
        let (name, _) = self.symbols.indices_by_name.get_key_value(name)?;
        let mut kinds_by_name = self.kinds_by_name.borrow_mut();
        let kinds = kinds_by_name.entry(name).or_insert_with(|| {
            let mut kinds = Kinds::new();
            for index in self.named(name) {
                let kind = self.symbols.symbols[index].kind;
                if let Some(full_name) = self.symbols.full_names[index].as_deref() {
                    let known = kinds.entry(full_name).or_default();
                    if !known.contains(&kind) {
                        known.push(kind);
                    }
                }
            }
            Rc::new(kinds)
        });
        Some(Rc::clone(kinds))
    }

    /// The first namespace that declares the name as one of `kinds`.
    fn found_in<'n>(&self, name: &Name<'n>, kinds: &[SymbolKind]) -> Option<&'n str> {
        let declared = self.kinds(name.name)?;
        name.namespaces.iter().copied().find(|namespace| {
            declared
                .get(&*name_in(namespace, name.name))
                .is_some_and(|declared| declared.iter().any(|kind| kinds.contains(kind)))
        })
    }

    fn can_mean(&self, mention: &Mention<'_>, path: &Path, target: usize) -> bool {
        let symbol = &self.symbols.symbols[target];
        let Some(full_name) = self.symbols.full_names[target].as_deref() else {
            return match mention {
                Mention::Namespace(name) => {
                    symbol.kind == SymbolKind::Module && symbol.name == *name
                }
                Mention::Nested(starts, _) => {
                    symbol.path == path && starts.binary_search(&symbol.span.start_byte).is_ok()
                }
                _ => false,
            };
        };
        let is_found = |name: &Name<'_>, kinds: &[SymbolKind]| {
            kinds.contains(&symbol.kind)
                && self.found_in(name, kinds) == Some(namespace_of(full_name))
        };
        let enum_name = full_name.rsplit_once('.').map(|(enum_name, _)| enum_name);
        match mention {
            Mention::Namespace(_) | Mention::Nested(..) => false,
            Mention::Type(name) => is_found(name, TYPES),
            Mention::VariantOf(name) => enum_name.is_some_and(|enum_name| {
                // An alias can have another name than the enum it stands for.
                self.found_in(name, ALIASES).is_some()
                    || self
                        .found_in(name, TYPES)
                        .is_some_and(|namespace| enum_name == name_in(namespace, name.name))
            }),
            Mention::Pattern {
                constant,
                variants,
                value,
            } => match (enum_name, self.resolved(value)) {
                (Some(enum_name), ResolvedType::Named(name, _)) => name == enum_name,
                (Some(enum_name), _) => variants.iter().all(|variant| {
                    let variant_name = format!("{enum_name}.{variant}");
                    self.kinds(variant)
                        .is_some_and(|kinds| kinds.contains_key(variant_name.as_str()))
                }),
                (None, _) => is_found(constant, VARIABLES),
            },
            Mention::Call(name, _) => is_found(name, FUNCTIONS),
            Mention::Method(call, arguments) => {
                let type_namespace = match arguments.values.first() {
                    Some(Type::BuiltIn(_) | Type::Array(_)) => None,
                    Some(Type::Named(name, _)) if self.found_in(name, ALIASES).is_none() => {
                        self.found_in(name, TYPES)
                    }
                    // The type can be from any namespace, and only those are searched before this
                    // one.
                    _ if !namespace_of(full_name).is_empty() => {
                        return symbol.kind == SymbolKind::Function;
                    }
                    _ => None,
                };
                is_found(
                    &Name {
                        name: call.name,
                        namespaces: type_namespace
                            .into_iter()
                            .chain(call.namespaces.iter().copied())
                            .collect(),
                    },
                    FUNCTIONS,
                )
            }
            // A variable hides the functions of its name, except in calls.
            Mention::Value(name) => {
                is_found(name, VARIABLES)
                    || (self.found_in(name, VARIABLES).is_none()
                        && (is_found(name, FUNCTIONS) || is_found(name, TYPES)))
            }
        }
    }
}

impl Lookup<'_> {
    /// Signatures of the functions among `targets`, unless there is only one to choose from.
    fn overloads(
        &self,
        targets: Vec<usize>,
        read_source: impl Fn(&Path) -> Option<String>,
    ) -> Overloads {
        let mut functions_by_path: BTreeMap<&Path, Vec<usize>> = BTreeMap::new();
        for target in &targets {
            let symbol = &self.symbols.symbols[*target];
            if symbol.kind == SymbolKind::Function {
                functions_by_path
                    .entry(&symbol.path)
                    .or_default()
                    .push(*target);
            }
        }
        if functions_by_path.values().map(Vec::len).sum::<usize>() < 2 {
            return Vec::new();
        }
        functions_by_path
            .into_iter()
            .filter_map(|(path, functions)| {
                with_file(&read_source(path)?, |file| {
                    let mut declarations = HashMap::new();
                    for node in file.root.descendants() {
                        if matches!(node.kind(), "function_declaration" | "extern_member") {
                            declarations.entry(node.start_byte()).or_insert(node);
                        }
                    }
                    let signature = |function: usize| {
                        let start = self.symbols.symbols[function].span.start_byte;
                        let declaration = declarations.get(&start)?;
                        Some((function, self.signature(file, *declaration)))
                    };
                    functions
                        .into_iter()
                        .filter_map(signature)
                        .collect::<Vec<_>>()
                })
            })
            .flatten()
            .collect()
    }

    fn signature<'n>(&self, file: &File<'n>, declaration: Node<'n>) -> Signature {
        let parameters = parts(declaration, "parameters")
            .filter(|parameter| parameter.kind() == "parameter")
            .collect::<Vec<_>>();
        let names_in_types = declaration
            .children()
            .filter(|part| !matches!(part.field_name(), Some("type_parameters" | "body")))
            .flat_map(|part| part.descendants())
            .filter(|node| node.kind() == "identifier")
            .map(|node| file.text(node))
            .collect::<HashSet<_>>();
        let type_parameters = parts(declaration, "type_parameters")
            .filter(|parameter| parameter.kind() == "type_parameter")
            .map(|parameter| file.field_text(parameter, "name"))
            .collect::<Vec<_>>();
        Signature {
            type_parameters: type_parameters.len(),
            without_value: type_parameters
                .iter()
                .filter(|name| !names_in_types.contains(*name))
                .count(),
            required: parameters
                .iter()
                .filter(|parameter| parameter.child_by_field_name("default").is_none())
                .count(),
            parameters: parameters
                .iter()
                .map(|parameter| {
                    parameter
                        .child_by_field_name("type")
                        .map_or(ResolvedType::Unknown, |written| {
                            self.resolved(&file.type_of(written, MAX_STEPS))
                        })
                })
                .collect(),
        }
    }

    fn resolved(&self, written: &Type<'_>) -> ResolvedType {
        match written {
            Type::Named(name, variant) if self.found_in(name, ALIASES).is_none() => self
                .found_in(name, TYPES)
                .map_or(ResolvedType::Unknown, |namespace| {
                    let full_name = name_in(namespace, name.name).into_owned();
                    ResolvedType::Named(full_name, (*variant).to_owned())
                }),
            Type::Array(element) => ResolvedType::Array(Box::new(self.resolved(element))),
            Type::BuiltIn(kind) => ResolvedType::BuiltIn(*kind),
            Type::OfValue(name)
                if self.found_in(name, VARIABLES).is_none()
                    && self.found_in(name, FUNCTIONS).is_some() =>
            {
                ResolvedType::BuiltIn(BuiltIn::Function)
            }
            Type::Named(..) | Type::OfValue(_) | Type::Unknown => ResolvedType::Unknown,
        }
    }

    /// The overloads that fit the arguments of a call. There are none if no function fits, as while
    /// the parameters of a function are being changed.
    fn fitting(
        &self,
        mention: &Mention<'_>,
        path: &Path,
        overloads: &Overloads,
    ) -> impl Iterator<Item = usize> {
        let arguments = match mention {
            Mention::Call(_, arguments)
            | Mention::Method(_, arguments)
            | Mention::Nested(_, Some(arguments))
                if !overloads.is_empty() =>
            {
                let values = arguments.values.iter();
                let values = values.map(|argument| self.resolved(argument));
                Some((values.collect::<Vec<_>>(), arguments.types))
            }
            _ => None,
        };
        arguments.into_iter().flat_map(move |(values, types)| {
            overloads
                .iter()
                .filter(move |(function, signature)| {
                    signature.accepts(&values, types) && self.can_mean(mention, path, *function)
                })
                .map(|(function, _)| *function)
        })
    }
}

impl<'a> Type<'a> {
    /// The type of `x[0]` for an `x` of this one.
    fn element(self) -> Type<'a> {
        match self {
            Self::Array(element) => *element,
            _ => Self::Unknown,
        }
    }
}

impl Signature {
    /// Functions come after the values and stand for type parameters.
    fn accepts(&self, arguments: &[ResolvedType], types: usize) -> bool {
        let functions_needed = self.without_value.saturating_sub(types)..=self.type_parameters;
        (self.required..=self.parameters.len())
            .filter_map(|count| arguments.split_at_checked(count))
            .any(|(values, functions)| {
                functions_needed.contains(&functions.len())
                    && functions
                        .iter()
                        .all(|argument| ResolvedType::BuiltIn(BuiltIn::Function).can_be(argument))
                    && self
                        .parameters
                        .iter()
                        .zip(values)
                        .all(|(parameter, value)| parameter.can_be(value))
            })
    }
}

impl ResolvedType {
    fn can_be(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Unknown, _) | (_, Self::Unknown) => true,
            (Self::Named(name, variant), Self::Named(other_name, other_variant)) => {
                name == other_name
                    && (variant == other_variant || variant.is_empty() || other_variant.is_empty())
            }
            (Self::Array(element), Self::Array(other_element)) => element.can_be(other_element),
            _ => self == other,
        }
    }
}

/// The reverse of [`namespace_of`].
fn name_in<'a>(namespace: &str, name: &'a str) -> Cow<'a, str> {
    match namespace {
        "" => Cow::Borrowed(name),
        _ => Cow::Owned(format!("{namespace}::{name}")),
    }
}

/// A parsed file and the names it declares.
struct File<'a> {
    source: &'a str,
    root: Node<'a>,
    scopes: Scopes<'a>,
    /// What each `match` and `yield` that was asked for says, by the ID of its node.
    choices: RefCell<HashMap<usize, Choice<'a>>>,
}

/// The names in the patterns of a `match` or in the answers of a `yield`, and the value that is
/// matched.
type Choice<'a> = (Shared<&'a str>, Option<Node<'a>>);

fn with_file<T>(source: &str, read: impl FnOnce(&File<'_>) -> T) -> Option<T> {
    let tree = parser_for_language(SymbolLanguage::Goose)
        .ok()?
        .parse(source)?;
    let root = tree.root_node();
    Some(read(&File {
        source,
        root,
        scopes: Scopes::new(source, root),
        choices: RefCell::default(),
    }))
}

impl<'a> File<'a> {
    fn text(&self, node: Node<'_>) -> &'a str {
        node.utf8_text(self.source.as_bytes()).unwrap_or_default()
    }

    fn field_text(&self, node: Node<'_>, field: &str) -> &'a str {
        node.child_by_field_name(field)
            .map_or("", |child| self.text(child))
    }

    /// What the identifier `node` refers to, or `None` for a local, a field or the name of a
    /// declaration.
    fn mention(&self, node: Node<'a>) -> Option<Mention<'a>> {
        let mut path = node;
        if let Some(scoped) = node
            .parent()
            .filter(|node| node.kind() == "scoped_identifier")
        {
            if node.field_name() == Some("namespace") {
                return Some(Mention::Namespace(
                    self.scopes.without_alias(self.text(node)),
                ));
            }
            path = scoped;
        }
        let parent = path.parent()?;
        let field = path.field_name().unwrap_or_default();
        match (parent.kind(), field) {
            ("namespace_alias", "name") => {
                Some(Mention::Namespace(self.field_text(parent, "target")))
            }
            // Most packages declare a namespace with the name of their file.
            ("namespace_alias", _) | ("import_path", _) => {
                Some(Mention::Namespace(self.text(node)))
            }
            ("named_type", _) => self.type_name(path).map(Mention::Type),
            ("struct_literal" | "variant_constant", "name") => {
                self.type_name(path).map(Mention::Type)
            }
            ("struct_literal" | "variant_constant", _) => self
                .type_name(parent.child_by_field_name("name")?)
                .map(Mention::VariantOf),
            ("variant_type", _) => {
                match self.type_of(parent.child_by_field_name("target")?, MAX_STEPS) {
                    Type::Named(name, _) => Some(Mention::VariantOf(name)),
                    _ => None,
                }
            }
            ("variant_pattern", "variant")
            | ("pattern_list" | "range_pattern" | "negative_pattern", _)
            | ("yield_answers", _)
            | ("yield_expression", "answers") => Some(self.pattern(path)),
            ("field_expression", "field") => self.member(node, parent),
            ("call_expression", "function") => self.unless_local(path, Some(parent)),
            ("variable_declaration" | "field_initializer", "value")
            | ("parameter" | "field_declaration", "default")
            | ("for_expression", "iterable")
            | ("storage_name", "") => self.unless_local(path, None),
            (
                "namespace_declaration"
                | "struct_declaration"
                | "enum_declaration"
                | "enum_variant"
                | "type_alias_declaration"
                | "extern_member"
                | "field_declaration"
                | "field_initializer"
                | "parameter"
                | "type_parameter"
                | "integer_parameter"
                | "variable_declaration"
                | "function_value_parameter"
                | "for_expression"
                | "const_for_statement"
                | "const_for_arms"
                | "const_for_initializer"
                | "const_query"
                | "variant_pattern"
                | "storage_name",
                _,
            )
            | ("function_declaration", "name") => None,
            _ => self.unless_local(path, None),
        }
    }

    /// `f` in `x.f(a)`, or `Circle` in `Shape.Circle`. Otherwise it is a field.
    fn member(&self, node: Node<'a>, expression: Node<'a>) -> Option<Mention<'a>> {
        let value = expression.child_by_field_name("value")?;
        if expression.field_name() == Some("function")
            && let Some(call) = expression.parent()
        {
            let mut arguments = self.arguments(call);
            arguments
                .values
                .insert(0, self.value_type(value, MAX_STEPS));
            return Some(match self.nested_functions(node) {
                Some(starts) => Mention::Nested(starts, Some(arguments)),
                None => Mention::Method(self.name(node), arguments),
            });
        }
        (matches!(value.kind(), "identifier" | "scoped_identifier") && self.local(value).is_none())
            .then(|| Mention::VariantOf(self.name(value)))
    }

    /// A name in an expression, or the name of the function in `call`.
    fn unless_local(&self, path: Node<'a>, call: Option<Node<'a>>) -> Option<Mention<'a>> {
        if self.local(path).is_some() {
            return None;
        }
        let arguments = call.map(|call| self.arguments(call));
        Some(match (self.nested_functions(path), arguments) {
            (Some(starts), arguments) => Mention::Nested(starts, arguments),
            (None, Some(arguments)) => Mention::Call(self.name(path), arguments),
            (None, None) => Mention::Value(self.name(path)),
        })
    }

    fn arguments(&self, call: Node<'a>) -> Arguments<'a> {
        let parts = |field: &str| {
            call.child_by_field_name(field)
                .into_iter()
                .flat_map(|list| list.named_children())
                .filter(|part| !part.is_extra())
        };
        Arguments {
            values: parts("arguments")
                .chain(call.child_by_field_name("trailing"))
                .map(|argument| self.value_type(argument, MAX_STEPS))
                .collect(),
            types: parts("type_arguments").count(),
        }
    }

    fn type_name(&self, path: Node<'a>) -> Option<Name<'a>> {
        let is_type_parameter = path.kind() == "identifier"
            && self
                .scopes
                .is_type_parameter(self.text(path), path.start_byte());
        (!is_type_parameter).then(|| self.name(path))
    }

    /// The name that an `identifier` or `scoped_identifier` writes, with the places to look for it.
    fn name(&self, path: Node<'a>) -> Name<'a> {
        if path.kind() == "scoped_identifier" {
            let namespace = self
                .scopes
                .without_alias(self.field_text(path, "namespace"));
            return Name {
                name: self.field_text(path, "name"),
                namespaces: vec![namespace],
            };
        }
        let mut namespaces = vec![self.scopes.namespace_at(path.start_byte()), ""];
        namespaces.dedup();
        Name {
            name: self.text(path),
            namespaces,
        }
    }

    /// A name in an arm of a `match` or in the answers of a `yield`.
    fn pattern(&self, path: Node<'a>) -> Mention<'a> {
        let list = std::iter::successors(Some(path), Node::parent)
            .find(|node| matches!(node.kind(), "match_expression" | "yield_answers"));
        let (variants, value) = match list {
            Some(list) => self
                .choices
                .borrow_mut()
                .entry(list.id())
                .or_insert_with(|| self.choice(list))
                .clone(),
            None => (vec![self.text(path)].into(), None),
        };
        Mention::Pattern {
            constant: self.name(path),
            variants,
            value: value.map_or(Type::Unknown, |value| self.value_type(value, MAX_STEPS)),
        }
    }

    fn choice(&self, list: Node<'a>) -> Choice<'a> {
        let names = |list: Node<'a>| {
            list.named_children()
                .filter(|child| !child.is_extra())
                .map(|child| self.text(child))
                .collect()
        };
        let mut variants: Vec<&str> = if list.kind() == "match_expression" {
            list.children()
                .filter(|arm| arm.kind() == "match_arm")
                .filter_map(|arm| arm.child_by_field_name("pattern"))
                .flat_map(|pattern| match pattern.kind() {
                    "variant_pattern" => vec![self.field_text(pattern, "variant")],
                    "pattern_list" => names(pattern),
                    _ => Vec::new(),
                })
                .collect()
        } else {
            names(list)
        };
        variants.sort_unstable();
        variants.dedup();
        (variants.into(), list.child_by_field_name("value"))
    }

    fn local(&self, path: Node<'a>) -> Option<TypeSource<'a>> {
        (path.kind() == "identifier")
            .then(|| self.scopes.local(self.text(path), path.start_byte()))
            .flatten()
    }

    fn nested_functions(&self, path: Node<'a>) -> Option<Shared<usize>> {
        // A `scoped_identifier` equals no name.
        self.scopes.functions(self.text(path), path.start_byte())
    }

    /// The type that the source writes for a value. It is unknown after `steps` more.
    fn value_type(&self, value: Node<'a>, steps: usize) -> Type<'a> {
        let Some(steps) = steps.checked_sub(1) else {
            return Type::Unknown;
        };
        let of = |value: Option<Node<'a>>| {
            value.map_or(Type::Unknown, |value| self.value_type(value, steps))
        };
        match value.kind() {
            "identifier" => match self
                .local(value)
                .or_else(|| self.scopes.global(self.text(value)))
            {
                Some(TypeSource::Written(written)) => self.type_of(written, steps),
                Some(TypeSource::Value(value)) => self.value_type(value, steps),
                Some(TypeSource::ElementOf(array)) => self.value_type(array, steps).element(),
                Some(TypeSource::Number) => Type::BuiltIn(BuiltIn::Number),
                Some(TypeSource::Unknown) => Type::Unknown,
                None if self.nested_functions(value).is_some() => Type::BuiltIn(BuiltIn::Function),
                None => Type::OfValue(self.name(value)),
            },
            "scoped_identifier" => Type::OfValue(self.name(value)),
            "struct_literal" | "variant_constant" => value
                .child_by_field_name("name")
                .and_then(|name| self.type_name(name))
                .map_or(Type::Unknown, |name| {
                    Type::Named(name, self.field_text(value, "variant"))
                }),
            "parenthesized_expression" => {
                of(value.named_children().find(|child| !child.is_extra()))
            }
            "cast_expression" => value
                .child_by_field_name("type")
                .map_or(Type::Unknown, |written| self.type_of(written, steps)),
            "unary_expression" => match self.field_text(value, "operator") {
                "&" => of(value.child_by_field_name("operand")),
                "!" => Type::BuiltIn(BuiltIn::Bool),
                _ => Type::Unknown,
            },
            "binary_expression" => match self.field_text(value, "operator") {
                "&&" | "||" | "==" | "!=" | "<" | "<=" | ">" | ">=" => Type::BuiltIn(BuiltIn::Bool),
                _ => Type::Unknown,
            },
            "boolean_literal" => Type::BuiltIn(BuiltIn::Bool),
            "int_literal" | "float_literal" | "char_literal" => Type::BuiltIn(BuiltIn::Number),
            "string_literal" | "raw_string_literal" => {
                Type::Array(Box::new(Type::BuiltIn(BuiltIn::Number)))
            }
            "array_literal" => Type::Array(Box::new(
                // `[..n]` has a capacity and no element.
                of(value
                    .named_children()
                    .find(|child| !child.is_extra() && child.field_name() != Some("capacity"))),
            )),
            "slice_expression" => match of(value.child_by_field_name("value")) {
                array @ Type::Array(_) => array,
                _ => Type::Array(Box::new(Type::Unknown)),
            },
            "index_expression" => of(value.child_by_field_name("value")).element(),
            "function_value" => Type::BuiltIn(BuiltIn::Function),
            _ => Type::Unknown,
        }
    }

    fn type_of(&self, written: Node<'a>, steps: usize) -> Type<'a> {
        let Some(steps) = steps.checked_sub(1) else {
            return Type::Unknown;
        };
        let of = |written: Option<Node<'a>>| {
            written.map_or(Type::Unknown, |written| self.type_of(written, steps))
        };
        match written.kind() {
            "named_type" => written
                .child_by_field_name("name")
                .and_then(|name| self.type_name(name))
                .map_or(Type::Unknown, |name| Type::Named(name, "")),
            "variant_type" => match of(written.child_by_field_name("target")) {
                Type::Named(name, _) => Type::Named(name, self.field_text(written, "variant")),
                other => other,
            },
            "reference_type" | "optional_type" | "variable_mode_type" => {
                of(written.child_by_field_name("target"))
            }
            "const_type" | "linear_type" | "parenthesized_type" => {
                of(written.named_children().find(|child| !child.is_extra()))
            }
            "primitive_type" if self.text(written) == "bool" => Type::BuiltIn(BuiltIn::Bool),
            "primitive_type" | "index_type" => Type::BuiltIn(BuiltIn::Number),
            "array_type" | "slice_type" => {
                Type::Array(Box::new(of(written.child_by_field_name("element"))))
            }
            "function_type" => Type::BuiltIn(BuiltIn::Function),
            _ => Type::Unknown,
        }
    }
}
