//! Blood reference resolution from declared types and source-ordered local bindings.
//! When [`Type::Unknown`] prevents a reliable lookup, potential project references
//! remain in [`ResolvedNames::unsettled`] rather than linking to a guessed declaration.

use std::cell::Cell;
use std::collections::HashSet;
use std::ops::Range;
use std::rc::Rc;
use std::sync::{Arc, LazyLock};

use frigg_scip_codec::ScipSymbolKind;
use frigg_syntax::{KindTable, Node};
use smallvec::SmallVec;

use super::declarations::{
    Field, Found, Item, ItemId, ItemKind, MAX_TYPE_PARTS, OUTSIDE, Position, ProjectView, Scope,
    Shape, Signature, TypeExpr, TypeHead, TypeParameter, child_of_kind, declared_path,
    has_too_many_type_parameters, is_name, is_type, look_up, name_text, namespace_name, paths_in,
    text, type_expr,
};
use super::{MAX_NAME_BYTES, last_segment, starts_uppercase};

/// Limit recursive traversal; deeper expressions cannot supply type information.
const MAX_DEPTH: u32 = 600;
/// Fixed plus per-byte work budget for type traversal, trait lookup and name comparisons.
const STEPS: u64 = 1 << 12;
const STEPS_PER_BYTE: u64 = 32;
/// Charge name comparisons in batches.
const NAMES_PER_STEP: usize = 16;
const STEPS_PER_TRAIT: usize = 16;
/// Bounds alias expansion even for cycles.
const MAX_ALIASES: u32 = 32;
/// Maximum uninterrupted chain of member accesses to fold into a path.
const MAX_PATH_NAMES: usize = 64;

/// Inferred value type after substituting known type arguments.
#[derive(Debug, Clone, PartialEq)]
enum Type {
    Unknown,
    Item(ItemId, Rc<[Type]>),
    Scalar(&'static str),
    List(Rc<Type>),
    Tuple(Rc<[Type]>),
    Function(Rc<[Type]>, Rc<Type>),
    /// Enclosing type parameter or `Self` inside a trait.
    Parameter(Rc<str>),
    Range(Rc<Type>),
    /// Return type and declared failures, including unresolved alternatives.
    Fallible(Rc<Type>, Rc<[Type]>),
    /// One of several error types.
    OneOf(Rc<[Type]>),
}

impl Type {
    fn is_known(&self) -> bool {
        *self != Self::Unknown
    }

    /// Discards the failure channel without unwrapping `Option` or `Result`.
    fn value(self) -> Self {
        match self {
            Self::Fallible(value, _) => (*value).clone(),
            other => other,
        }
    }

    fn parts(&self) -> &[Self] {
        match self {
            Self::Item(_, parts) | Self::Tuple(parts) | Self::OneOf(parts) => parts,
            Self::List(part) | Self::Range(part) | Self::Fallible(part, _) => {
                std::slice::from_ref(part)
            }
            Self::Function(..) | Self::Unknown | Self::Scalar(_) | Self::Parameter(_) => &[],
        }
    }

    fn is_complete(&self) -> bool {
        self.is_known() && self.parts().iter().all(Self::is_complete)
    }

    fn fits(&self, budget: &mut u32) -> bool {
        let Some(rest) = budget.checked_sub(1) else {
            return false;
        };
        *budget = rest;
        let more: (&[Self], &[Self]) = match self {
            Self::Function(parameters, result) => (parameters, std::slice::from_ref(result)),
            Self::Fallible(_, failures) => (self.parts(), failures),
            _ => (self.parts(), &[]),
        };
        more.0.iter().chain(more.1).all(|part| part.fits(budget))
    }

    /// Fall back to [`Self::Unknown`] on excessive traversal cost. Shared subtrees
    /// count once per occurrence, not once per allocation.
    fn limited(self) -> Self {
        if self.fits(&mut MAX_TYPE_PARTS.clone()) {
            self
        } else {
            Self::Unknown
        }
    }

    fn or(self, other: &Self) -> Self {
        if self.is_known() { self } else { other.clone() }
    }
}

/// A file-local binding or a project item and its variant and field indices.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Target {
    Local(u32),
    Item(ItemId),
    Variant(ItemId, u32),
    Field(ItemId, u32),
    VariantField(ItemId, u32, u32),
}

/// Source occurrence linked to a declaration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Site {
    pub position: Position,
    pub target: Target,
}

#[derive(Debug)]
pub(super) struct LocalDefinition {
    pub name: Box<str>,
    pub position: Position,
    pub kind: ScipSymbolKind,
}

/// File references and local definitions for SCIP emission.
#[derive(Debug, Default)]
pub(super) struct ResolvedNames {
    pub locals: Vec<LocalDefinition>,
    /// Further definition sites of a local introduced by the first alternative of `|`.
    pub alternatives: Vec<(u32, Position)>,
    pub sites: Vec<Site>,
    /// Possible project references without a reliable target.
    pub unsettled: Vec<(Position, Box<str>)>,
    /// Names of declarations outside the project.
    pub outside: Vec<(Position, Box<str>)>,
    /// The file exhausted its work budget; previously resolved sites remain valid.
    pub is_unfinished: bool,
}

/// Resolved base of a call, member access or literal.
#[derive(Debug, Clone)]
enum Subject {
    Value(Type),
    Function {
        id: ItemId,
        /// The value before the dot in `line.total()`.
        receiver: Option<Type>,
    },
    Variant(ItemId, u32),
    /// A type, service or layer.
    Item(ItemId),
    /// A type parameter or `Self`, as in `T.new()`.
    Type(Type),
}

/// Substitutions for generic parameters and `Self`.
struct Bindings<'b> {
    parameters: SmallVec<[(&'b str, Type); 4]>,
    self_type: Type,
    /// Only locally written types can capture an unbound `T` from the enclosing declaration.
    is_own: bool,
}

impl<'b> Bindings<'b> {
    fn of(parameters: impl Iterator<Item = &'b TypeParameter>) -> Self {
        let unknown = |parameter: &'b TypeParameter| (&*parameter.name, Type::Unknown);
        Self {
            parameters: parameters.map(unknown).collect(),
            self_type: Type::Unknown,
            is_own: false,
        }
    }

    fn with_arguments(
        parameters: impl Iterator<Item = &'b TypeParameter>,
        arguments: &[Type],
    ) -> Self {
        let mut bindings = Self::of(parameters);
        for ((_, bound), argument) in bindings.parameters.iter_mut().zip(arguments) {
            *bound = argument.clone();
        }
        bindings
    }

    fn arguments(&self) -> Rc<[Type]> {
        let types = self.parameters.iter().map(|(_, bound)| bound.clone());
        types.collect()
    }
}

#[derive(Default)]
struct Arguments<'t> {
    written: Vec<Node<'t>>,
    trailing_closure: Option<Node<'t>>,
}

/// Controls which pattern names introduce locals.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Binds {
    All,
    /// Bind lowercase names and shorthand fields. A bare `Broken` is a comparison.
    Destructure,
}

#[derive(Clone, Copy)]
struct Pattern<'p> {
    binds: Binds,
    /// Only the first alternative introduces locals. Later ones rebind them by name.
    first: Option<&'p [Local<'p>]>,
}

/// Type positions exclude value-only declarations during path lookup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    Value,
    Type,
}

struct Loop {
    states: Vec<Type>,
    result: Type,
}

/// Standard library identities used for collection, iteration and unwrapping syntax.
#[derive(Debug, Clone, Copy)]
struct StandardTypes {
    vec: Option<ItemId>,
    set: Option<ItemId>,
    option: Option<ItemId>,
    result: Option<ItemId>,
    iter: Option<ItemId>,
}

struct Local<'a> {
    name: &'a str,
    ty: Type,
    /// Index in `ResolvedNames::locals`, not the reusable lexical stack slot.
    number: Option<u32>,
}

/// Type and value bindings have separate scopes but share the file's local symbol numbers.
struct ScopedParameter<'a> {
    name: &'a str,
    /// An ambiguous header still shadows outer types, but supplies neither a target nor bounds.
    definition: Option<(u32, &'a TypeParameter)>,
}

struct Resolver<'a> {
    project: &'a ProjectView<'a>,
    source: &'a str,
    namespace: Arc<str>,
    /// See [`Scope::owner`].
    owner: &'a str,
    standard: StandardTypes,
    type_parameters: Vec<ScopedParameter<'a>>,
    self_type: Type,
    /// Enclosing trait supplying methods for `Self`.
    self_trait: Option<ItemId>,
    locals: Vec<Local<'a>>,
    /// Byte offset of the dot and receiver for a split `assert Row {}.key`.
    split_receiver: Option<(usize, Type)>,
    /// Syntax errors in this declaration may hide a `let` or parameter.
    is_broken: bool,
    /// Potential hidden bindings, collected only for files with syntax errors.
    possible_locals: HashSet<&'a str>,
    result: Type,
    failures: Type,
    /// Failures propagated in the innermost guarded expression. An empty slice means
    /// none yet; `None` means outside a guard or conflicting/incomplete evidence.
    propagated: Option<Rc<[Type]>>,
    loops: Vec<Loop>,
    depth: u32,
    steps: Cell<u64>,
    names: ResolvedNames,
    /// Byte offsets at which lines start.
    lines: Vec<usize>,
    /// One bit per source byte marks name starts already handled before the fallback scan.
    settled: Vec<u64>,
}

/// Resolves one file against its dependency-tracking project view. Package manifests
/// contribute only their entry point; ordinary sources also retain unresolved names.
pub(super) fn resolve_file(
    project: &ProjectView<'_>,
    source: &str,
    root: Node<'_>,
    is_manifest: bool,
) -> ResolvedNames {
    let standard = |name: &str| project.find(name).item();
    let line_ends = source
        .bytes()
        .enumerate()
        .filter(|(_, byte)| *byte == b'\n');
    let mut resolver = Resolver {
        project,
        source,
        namespace: Arc::from(""),
        owner: "",
        standard: StandardTypes {
            vec: standard("std.Vec"),
            set: standard("std.Set"),
            option: standard("std.Option"),
            result: standard("std.Result"),
            iter: standard("std.Iter"),
        },
        type_parameters: Vec::new(),
        self_type: Type::Unknown,
        self_trait: None,
        locals: Vec::new(),
        split_receiver: None,
        is_broken: false,
        possible_locals: match root.has_error() {
            true => possible_locals(source).into_iter().collect(),
            false => HashSet::new(),
        },
        result: Type::Unknown,
        failures: Type::Unknown,
        propagated: None,
        loops: Vec::new(),
        depth: 0,
        steps: Cell::new(STEPS + STEPS_PER_BYTE * source.len() as u64),
        names: ResolvedNames::default(),
        lines: [0]
            .into_iter()
            .chain(line_ends.map(|(at, _)| at + 1))
            .collect(),
        settled: vec![0; source.len() / 64 + 1],
    };
    if is_manifest {
        child_of_kind(root, "manifest_item")
            .into_iter()
            .for_each(|manifest| resolver.manifest(manifest));
    } else {
        resolver.items(root);
        resolver.add_unsettled_names(root);
    }
    let is_unfinished = resolver.is_spent();
    let mut names = resolver.names;
    names.is_unfinished = is_unfinished;
    names.sites.sort_by_key(|site| site.position);
    names.sites.dedup();
    names
}

/// Named children without comments.
fn parts(node: Node<'_>) -> impl Iterator<Item = Node<'_>> {
    node.named_children().filter(|child| !child.is_extra())
}

fn is_long_path(names: &[Node<'_>]) -> bool {
    let lengths = names.iter().map(|name| name.byte_range().len() + 1);
    lengths.sum::<usize>() > MAX_NAME_BYTES
}

/// Potential locals occur without a following member dot, as in `let total = 1`.
/// A namespace used only as a qualifier, such as `cart` in `cart.total()`, is excluded.
fn possible_locals(source: &str) -> Vec<&str> {
    let is_in_word = |character: char| character.is_ascii_alphanumeric() || character == '_';
    let mut names = Vec::new();
    let mut rest = source;
    while let Some(start) = rest.find(is_in_word) {
        let word = &rest[start..];
        let end = word.find(|character| !is_in_word(character));
        let (word, after) = word.split_at(end.unwrap_or(word.len()));
        let has_dot = after.starts_with('.') && !after.starts_with("..");
        if !has_dot && !starts_uppercase(word) {
            names.push(word);
        }
        rest = after;
    }
    names
}

fn has_token(node: Node<'_>, token: &str) -> bool {
    child_of_kind(node, token).is_some()
}

impl<'a> Resolver<'a> {
    /// In `entry: "app.main"`, only `main` receives the source reference.
    fn manifest(&mut self, manifest: Node<'a>) {
        let written = |field: &str| {
            let mut fields = manifest.children();
            let field = fields.find(|node| {
                let name = node.child_by_field_name("name");
                name.is_some_and(|name| text(name, self.source) == field)
            });
            let value = field?.child_by_field_name("value")?;
            let written = text(value, self.source).strip_prefix('"')?;
            Some((value.start_byte() + 1, written.strip_suffix('"')?))
        };
        let Some((start, path)) = written("entry") else {
            return;
        };
        let found = self.project.resolve(self.scope(), path).item();
        // Restrict ambiguous entry points to `src` to exclude same-named benchmark functions.
        let entry = found.or_else(|| self.project.find_below(written("src")?.1, path));
        if let Some(entry) = entry {
            let end = start + path.len();
            let function = end - last_segment(path).len()..end;
            let position = self.position_of(&function);
            self.record_at(function.start, position, Target::Item(entry));
        }
    }

    fn items(&mut self, parent: Node<'a>) {
        if self.depth == MAX_DEPTH {
            return;
        }
        self.depth += 1;
        for node in parent.children() {
            match node.kind() {
                "namespace_item" => {
                    self.namespace = namespace_name(node, self.source);
                    let names = node.children().filter(is_name);
                    names.for_each(|name| self.settle(name));
                }
                "ERROR" => {
                    // Recovered statements may refer to parameters missing from the tree.
                    let is_broken = std::mem::replace(&mut self.is_broken, true);
                    self.items(node);
                    self.is_broken = is_broken;
                }
                _ => self.item(node),
            }
        }
        self.depth -= 1;
    }

    fn item(&mut self, node: Node<'a>) {
        let own_parameters = self.type_parameters.len();
        let own_locals = self.locals.len();
        let outer_owner = self.owner;
        let declared = declared_path(node, self.source);
        let id = declared
            .as_ref()
            .and_then(|(_, position)| self.project.item_at(*position));
        let is_left_out = declared.is_some_and(|(name, _)| name.len() > MAX_NAME_BYTES)
            || has_too_many_type_parameters(node);
        if let Some(id) = id {
            let item = self.project.item(id);
            if !is_left_out {
                self.declare_type_parameters(node, self.project.type_parameters_of(item));
            }
            self.owner = &item.owner;
            let names = node.children_by_field_name("name");
            self.settle_declared_name(&names.filter(is_name).collect::<Vec<_>>(), id);
        }
        let outer_is_broken = self.is_broken;
        // Only layer members inherit parameters that a malformed outer declaration could hide.
        self.is_broken |=
            node.has_error() && !matches!(node.kind(), "impl_item" | "trait_item" | "service_item");
        match node.kind() {
            // Omitted declaration context cannot support reliable member lookup.
            _ if is_left_out => {}
            "impl_item" => self.implementation(node),
            "trait_item" | "service_item" | "layer_item" => {
                let outer = (self.self_type.clone(), self.self_trait);
                if node.kind() == "trait_item" {
                    self.self_type = Type::Parameter("Self".into());
                    self.self_trait = id;
                }
                self.members(node);
                (self.self_type, self.self_trait) = outer;
            }
            "struct_item" | "enum_item" => {
                self.self_type = id.map_or(Type::Unknown, |id| self.declared_type(id));
                self.members(node);
                self.self_type = Type::Unknown;
            }
            "fn_item" => self.function(node, id),
            "test_item" => {
                self.result = Type::Unknown;
                self.failures = Type::Unknown;
                self.members(node);
            }
            "type_item" => {
                let refined = id.map(|id| self.expand(&self.declared_type(id)));
                self.locals.push(Local {
                    name: "self",
                    ty: refined.unwrap_or(Type::Unknown),
                    number: None,
                });
                self.members(node);
            }
            _ => self.members(node),
        }
        self.is_broken = outer_is_broken;
        self.owner = outer_owner;
        self.type_parameters.truncate(own_parameters);
        self.locals.truncate(own_locals);
    }

    fn implementation(&mut self, node: Node<'a>) {
        if let Some(implementing) = node.child_by_field_name("type") {
            let impls = self.project.impls_in_file();
            let position = Position::of(implementing);
            let index = impls.binary_search_by_key(&position, |declared| declared.position);
            if let Ok(index) = index {
                let parameters = self.project.type_parameters_of_impl(&impls[index]);
                self.declare_type_parameters(node, parameters);
                self.self_type = self.lower_own(&impls[index].implementing);
            } else if node.child_by_field_name("trait").is_some() {
                // The impl was omitted during declaration collection.
                return;
            }
        }
        self.members(node);
        self.self_type = Type::Unknown;
    }

    fn members(&mut self, node: Node<'a>) {
        if self.depth == MAX_DEPTH {
            return;
        }
        self.depth += 1;
        let mut parameters = 0..0;
        for child in node.children() {
            match child.kind() {
                "fn_item" | "const_item" => self.item(child),
                "ERROR" => {
                    let is_broken = std::mem::replace(&mut self.is_broken, true);
                    self.members(child);
                    self.is_broken = is_broken;
                }
                "parameters" => parameters = self.parameters(child),
                "field" => {
                    let written = self.annotation(child, "type");
                    if let Some(default) = child.child_by_field_name("default") {
                        self.value(default, &written);
                    }
                    self.settle_field(child, "name");
                    self.attributes(child);
                }
                "variant" => {
                    self.settle_field(child, "name");
                    self.members(child);
                }
                "let_member" => {
                    let written = self.annotation(child, "type");
                    let found = child
                        .child_by_field_name("value")
                        .map_or(Type::Unknown, |value| self.value(value, &written));
                    if let Some(name) = child.child_by_field_name("name") {
                        self.declare(name, written.or(&found), ScipSymbolKind::Variable);
                    }
                }
                "type_parameters" | "where_clause" => self.type_parameter_list(child),
                "attribute" => self.attribute(child),
                "needs_clause" | "fails_clause" | "brace_list" => self.type_paths_in(child),
                "from_clause" => self.lenders(child, parameters.clone()),
                "ensures_clause" => {
                    let result = Rc::new([self.result.clone()]);
                    let check = Type::Function(result, Rc::new(Type::Scalar("bool")));
                    self.inner_values(child, &check);
                }
                "requires_clause" => self.inner_values(child, &Type::Scalar("bool")),
                "visibility" | "string" => {}
                _ if is_type(&child) => self.type_names(child),
                _ if child.is_named() && !child.is_extra() && !is_name(&child) => {
                    let expected = match node.kind() {
                        "const_item" => self.annotation(node, "type"),
                        "fn_item" => self.result.clone(),
                        _ => Type::Unknown,
                    };
                    self.value(child, &expected);
                }
                _ => {}
            }
        }
        self.depth -= 1;
    }

    fn function(&mut self, node: Node<'a>, id: Option<ItemId>) {
        let signature = id.map(|id| &self.project.item(id).shape);
        let outer_result = std::mem::replace(&mut self.result, Type::Unknown);
        let outer_failures = std::mem::replace(&mut self.failures, Type::Unknown);
        if let Some(Shape::Function(signature)) = signature {
            self.result = self.lower_own(&signature.result);
            let failures = signature.failures.iter();
            let failures = failures.map(|written| self.lower_own(written)).collect();
            self.failures = Type::OneOf(failures).limited();
        }
        self.members(node);
        self.result = outer_result;
        self.failures = outer_failures;
    }

    fn parameters(&mut self, list: Node<'a>) -> Range<usize> {
        let first = self.locals.len();
        let mut clauses = SmallVec::<[_; 1]>::new();
        for parameter in parts(list) {
            if parameter.kind() != "parameter" {
                continue;
            }
            self.attributes(parameter);
            let written = self.annotation(parameter, "type");
            if matches!(written, Type::Function(..))
                && let Some(ty) = parameter.child_by_field_name("type")
                && let Some(clause) = child_of_kind(ty, "from_clause")
            {
                clauses.push(clause);
            }
            if let Some(default) = parameter.child_by_field_name("default") {
                self.value(default, &written);
            }
            if let Some(name) = parameter.child_by_field_name("name") {
                self.declare(name, written, ScipSymbolKind::Parameter);
            }
        }
        // A callback can name itself and later siblings. Don't expose them to defaults.
        let parameters = first..self.locals.len();
        for clause in clauses {
            self.lenders(clause, parameters.clone());
        }
        parameters
    }

    /// Register the whole header before lowering the signature or visiting any bounds. Only
    /// parameters written here introduce locals: inherited parameters are already on the stack.
    fn declare_type_parameters(
        &mut self,
        node: Node<'a>,
        parameters: impl Iterator<Item = &'a TypeParameter> + Clone,
    ) {
        let lists = node
            .children()
            .filter(|child| matches!(child.kind(), "type_parameters" | "where_clause"));
        for list in lists {
            // `has_too_many_type_parameters` bounds both the list and each spelling.
            let names = parts(list)
                .filter(|part| part.kind() == "type_parameter")
                .filter_map(|part| part.child_by_field_name("name"))
                .filter(|name| is_name(name) && !name.is_missing())
                .map(|name| (name, name_text(name, self.source)))
                .collect::<SmallVec<[_; 4]>>();
            for &(name, written) in &names {
                if self.is_spent() {
                    return;
                }
                // `where` adds bounds, never a second definition. An unmatched one must
                // not redirect signature and body references to a project type either.
                let repeated = list.kind() == "where_clause";
                if repeated && self.scoped_parameter(written).is_some() {
                    continue;
                }
                let duplicate = names
                    .iter()
                    .any(|&(other, text)| other != name && text == written);
                let definition = if repeated || list.has_error() || duplicate {
                    None
                } else {
                    // The declaration index lists a method's own bounds before inherited ones.
                    let declared = parameters.clone().find(|p| &*p.name == written);
                    declared.and_then(|parameter| {
                        self.define_local(name, ScipSymbolKind::TypeParameter)
                            .map(|number| (number, parameter))
                    })
                };
                self.type_parameters.push(ScopedParameter {
                    name: written,
                    definition,
                });
            }
        }
    }

    fn type_parameter_list(&mut self, list: Node<'a>) {
        for parameter in parts(list) {
            if list.kind() == "where_clause"
                && let Some(name) = parameter.child_by_field_name("name")
            {
                self.refer_type_parameter(name);
            }
            for bound in parts(parameter).filter(is_type) {
                self.type_names(bound);
            }
        }
    }

    fn attributes(&mut self, node: Node<'a>) {
        parts(node)
            .filter(|part| part.kind() == "attribute")
            .for_each(|attribute| self.attribute(attribute));
    }

    /// Distinguishes compiler options, trait references and values in attributes such as
    /// `@inline(always)`, `@derive(Eq)` and `@std.Json(omit_empty: true)`.
    fn attribute(&mut self, attribute: Node<'a>) {
        let owner = paths_in(attribute).into_iter().next().unwrap_or_default();
        let kind_of_arguments = match owner[..] {
            [name] => match text(name, self.source) {
                "derive" => Some(ItemKind::Trait),
                "deriver" => Some(ItemKind::Function),
                _ => None,
            },
            _ => None,
        };
        let schema = self.attribute_name(&owner, ItemKind::Trait).and_then(|id| {
            let Shape::Type(TypeExpr::Item(schema, _)) = self.project.item(id).shape else {
                return None;
            };
            let item = self.project.item(schema);
            match &item.shape {
                Shape::Fields(fields) if item.kind == ItemKind::Struct => Some((schema, fields)),
                _ => None,
            }
        });
        for argument in parts(attribute) {
            if argument.kind() != "attribute_argument" {
                continue;
            }
            if let Some(key) = argument.child_by_field_name("key") {
                let name = name_text(key, self.source);
                if let Some((id, fields)) = schema
                    && let Some(index) = self.index_of_field(fields, name)
                    && self.index_of_field(&fields[index + 1..], name).is_none()
                    && !self.is_spent()
                {
                    self.record(key, Target::Field(id, index as u32));
                } else {
                    // Field names need not be project items. Always emit the open occurrence.
                    self.settle(key);
                    self.names.unsettled.push((Position::of(key), name.into()));
                }
                if let Some(value) = argument.child_by_field_name("value") {
                    self.value(value, &Type::Unknown);
                }
                continue;
            }
            for value in parts(argument).filter(|part| !is_name(part)) {
                match (self.path_names(value), kind_of_arguments) {
                    (Some(names), Some(kind)) => {
                        self.attribute_name(&names, kind);
                    }
                    // A bare option like `always` is not a source reference.
                    (Some(names), None) if names.len() == 1 => self.settle(names[0]),
                    _ => {
                        self.value(value, &Type::Unknown);
                    }
                }
            }
        }
    }

    /// Require the expected declaration kind. Unqualified lowercase attributes like
    /// `inline` default to compiler directives when no matching trait resolves.
    fn attribute_name(&mut self, names: &[Node<'_>], kind: ItemKind) -> Option<ItemId> {
        if is_long_path(names) {
            return None;
        }
        let starts = self.starts_of(names);
        let path = starts.last()?;
        let is_word = kind == ItemKind::Trait && names.len() == 1 && !starts_uppercase(path);
        match self.project.resolve(self.scope(), path) {
            Found::One(id) if self.project.item(id).kind == kind => {
                self.record_path(names, id);
                return Some(id);
            }
            Found::Unclear if !is_word => {}
            Found::Nothing if !is_word && self.is_declared(&starts) => {}
            _ => names.iter().for_each(|name| self.settle(*name)),
        }
        None
    }

    fn type_paths_in(&mut self, clause: Node<'_>) {
        for path in paths_in(clause) {
            self.type_path(&path);
        }
    }

    fn type_path(&mut self, names: &[Node<'_>]) {
        if let [name] = names {
            if name_text(*name, self.source) == "buf" {
                self.settle(*name);
                return;
            }
            if self.refer_type_parameter(*name) {
                return;
            }
        }
        self.resolve_names(names, Place::Type);
    }

    fn annotation(&mut self, node: Node<'a>, field: &str) -> Type {
        let Some(written) = node.child_by_field_name(field) else {
            return Type::Unknown;
        };
        self.type_names(written);
        self.written_type(written)
    }

    fn written_type(&self, node: Node<'a>) -> Type {
        let mut written = type_expr(node, self.source);
        look_up(&mut written, &|path| {
            if self.scoped_parameter(path).is_some() {
                return None;
            }
            self.project.resolve(self.scope(), path).item()
        });
        self.lower_own(&written)
    }

    fn scope(&self) -> Scope<'_> {
        Scope {
            namespace: &self.namespace,
            owner: self.owner,
        }
    }

    fn spend(&self, steps: usize) {
        self.steps
            .set(self.steps.get().saturating_sub(steps as u64));
    }

    fn is_spent(&self) -> bool {
        self.steps.get() == 0
    }

    /// Restricts the linear scan to comparisons affordable under the remaining budget.
    fn index_of<'n>(
        &self,
        name: &str,
        names: impl ExactSizeIterator<Item = &'n str>,
    ) -> Option<usize> {
        let most = (self.steps.get() as usize).saturating_mul(NAMES_PER_STEP);
        let count = names.len().min(most);
        let index = names.take(count).position(|other| other == name);
        self.spend(index.unwrap_or(count) / NAMES_PER_STEP + 1);
        index
    }

    fn scoped_parameter(&self, name: &str) -> Option<&ScopedParameter<'a>> {
        if self.type_parameters.is_empty() {
            return None;
        }
        let latest_first = self
            .type_parameters
            .iter()
            .rev()
            .map(|parameter| parameter.name);
        let index = self.index_of(name, latest_first)?;
        Some(&self.type_parameters[self.type_parameters.len() - 1 - index])
    }

    fn type_parameter(&self, name: &str) -> Option<&'a TypeParameter> {
        let (_, parameter) = self.scoped_parameter(name)?.definition?;
        Some(parameter)
    }

    /// Even a damaged declaration blocks fallback to an unrelated project item.
    fn refer_type_parameter(&mut self, name: Node<'_>) -> bool {
        let Some(parameter) = self.scoped_parameter(name_text(name, self.source)) else {
            return false;
        };
        if let Some((number, _)) = parameter.definition {
            self.record(name, Target::Local(number));
        }
        true
    }

    fn type_names(&mut self, node: Node<'a>) {
        let mut pending = vec![node];
        while let Some(node) = pending.pop() {
            match node.kind() {
                "type_path" => {
                    let segments = parts(node).collect::<Vec<_>>();
                    let names = segments
                        .iter()
                        .filter_map(|segment| segment.children().next());
                    self.type_path(&names.collect::<Vec<_>>());
                    pending.extend(
                        segments
                            .iter()
                            .filter_map(|segment| child_of_kind(*segment, "type_arguments")),
                    );
                }
                "closure_type_parameter" => {
                    self.settle_field(node, "name");
                    pending.extend(node.child_by_field_name("type"));
                }
                // Only a parameter's own closure type can name lenders, handled in `parameters`.
                "from_clause" => node
                    .descendants()
                    .filter(is_name)
                    .for_each(|name| self.settle(name)),
                "fails_clause" => self.type_paths_in(node),
                _ if is_type(&node) || node.kind() == "type_arguments" => {
                    pending.extend(parts(node));
                }
                "number" => {}
                _ => {
                    self.value(node, &Type::Unknown);
                }
            }
        }
    }

    fn settle(&mut self, name: Node<'_>) {
        let start = name.start_byte();
        self.settled[start / 64] |= 1 << (start % 64);
    }

    fn is_settled(&self, start: usize) -> bool {
        self.settled[start / 64] & (1 << (start % 64)) != 0
    }

    fn settle_field(&mut self, node: Node<'_>, field: &str) {
        if let Some(name) = node.child_by_field_name(field) {
            self.settle(name);
        }
    }

    /// `from` names only unambiguous parameters of this list, never outer layer bindings.
    fn lenders(&mut self, clause: Node<'_>, parameters: Range<usize>) {
        for path in paths_in(clause) {
            let locals = &self.locals[parameters.clone()];
            let names = locals.iter().map(|local| local.name);
            if let [name] = path[..]
                && let written = name_text(name, self.source)
                && let Some(index) = self.index_of(written, names.clone())
                && self.index_of(written, names.skip(index + 1)).is_none()
                && let Some(number) = locals[index].number
            {
                self.record(name, Target::Local(number));
            } else {
                path.into_iter().for_each(|name| self.settle(name));
            }
        }
    }

    fn record(&mut self, name: Node<'_>, target: Target) {
        self.record_at(name.start_byte(), Position::of(name), target);
    }

    fn record_at(&mut self, start: usize, position: Position, target: Target) {
        if self.is_spent() {
            return;
        }
        self.settled[start / 64] |= 1 << (start % 64);
        let outside = match target {
            Target::Local(_) => false,
            Target::Item(id)
            | Target::Variant(id, _)
            | Target::Field(id, _)
            | Target::VariantField(id, ..) => self.project.item(id).file == OUTSIDE,
        };
        if outside {
            let source = self.source;
            self.add_outside(position, &source[start..start + position.length as usize]);
        } else {
            self.names.sites.push(Site { position, target });
        }
    }

    fn add_outside(&mut self, position: Position, name: &str) {
        let names = if self.project.can_miss(name) {
            &mut self.names.unsettled
        } else {
            &mut self.names.outside
        };
        names.push((position, name.into()));
    }

    /// Records the target and any intermediate type references in its path.
    fn record_path(&mut self, names: &[Node<'_>], id: ItemId) {
        let Some((last, before)) = names.split_last() else {
            return;
        };
        self.record(*last, Target::Item(id));
        self.settle_owners(before, id);
    }

    /// Exclude the defining identifier from references but resolve its qualifiers.
    fn settle_declared_name(&mut self, names: &[Node<'_>], id: ItemId) {
        if let Some((last, before)) = names.split_last() {
            self.settle(*last);
            self.settle_owners(before, id);
        }
    }

    fn settle_owners(&mut self, names: &[Node<'_>], id: ItemId) {
        let project = self.project;
        let owner = project
            .item(id)
            .name
            .rsplit_once('.')
            .and_then(|(owner, _)| project.find(owner).item());
        match owner {
            Some(owner) => self.record_path(names, owner),
            None => names.iter().for_each(|name| self.settle(*name)),
        }
    }

    /// Resolves the longest item prefix and returns its segment count. Ambiguity
    /// stops lookup rather than falling back to a shorter prefix.
    fn resolve_names(&mut self, names: &[Node<'_>], place: Place) -> Option<(ItemId, usize)> {
        if is_long_path(names) || self.is_spent() {
            return None;
        }
        let starts = self.starts_of(names);
        for used in (1..=names.len()).rev() {
            match self.project.resolve(self.scope(), &starts[used - 1]) {
                // Recovery after `let total: ` may consume a value from the next line as a type.
                Found::One(id) if place == Place::Type && !self.project.item(id).kind.is_type() => {
                    return None;
                }
                Found::One(id) => {
                    self.record_path(&names[..used], id);
                    return Some((id, used));
                }
                Found::Unclear => return None,
                Found::Nothing => {}
            }
        }
        // `image.Error` can be external, but a project namespace `codec` keeps
        // `codec.Wire_for_Tag` open because a derive can generate the function.
        if self.has_capitalized_member(names) {
            let can_be_inside = self.is_declared(&starts);
            for name in names {
                self.settle(*name);
                let (position, name) = (Position::of(*name), name_text(*name, self.source));
                if can_be_inside {
                    self.names.unsettled.push((position, name.into()));
                } else {
                    self.add_outside(position, name);
                }
            }
        }
        None
    }

    /// A capitalized member such as `Error` in `image.Error` rules out a local receiver.
    fn has_capitalized_member(&self, names: &[Node<'_>]) -> bool {
        let mut members = names.iter().skip(1);
        members.any(|name| starts_uppercase(name_text(*name, self.source)))
    }

    /// `a`, `a.b` and `a.b.c` for the path `a.b.c`.
    fn starts_of(&self, names: &[Node<'_>]) -> SmallVec<[String; 4]> {
        let mut path = String::new();
        let starts = names.iter().map(|name| {
            if !path.is_empty() {
                path.push('.');
            }
            path.push_str(name_text(*name, self.source));
            path.clone()
        });
        starts.collect()
    }

    fn is_declared(&self, starts: &[String]) -> bool {
        let mut starts = starts.iter();
        starts.any(|start| self.project.has_path(self.scope(), start))
    }

    fn define_local(&mut self, node: Node<'_>, kind: ScipSymbolKind) -> Option<u32> {
        let name = name_text(node, self.source);
        // A settled name still shadows outer bindings, but gets no new symbol.
        let number = if self.is_settled(node.start_byte()) || matches!(name, "" | "_") {
            None
        } else {
            let number = self.names.locals.len() as u32;
            self.names.locals.push(LocalDefinition {
                name: name.into(),
                position: Position::of(node),
                kind,
            });
            Some(number)
        };
        self.settle(node);
        number
    }

    fn declare(&mut self, node: Node<'_>, declared: Type, kind: ScipSymbolKind) {
        let number = self.define_local(node, kind);
        self.locals.push(Local {
            name: name_text(node, self.source),
            ty: declared.value(),
            number,
        });
    }

    fn local(&self, name: &str) -> Option<usize> {
        let latest_first = self.locals.iter().rev().map(|local| local.name);
        let index = self.index_of(name, latest_first)?;
        Some(self.locals.len() - 1 - index)
    }

    fn refer_local(&mut self, local: usize, start: usize, position: Position) {
        if let Some(number) = self.locals[local].number {
            self.record_at(start, position, Target::Local(number));
        } else {
            // Synthetic bindings shadow project items but have no source definition.
            self.settled[start / 64] |= 1 << (start % 64);
        }
    }

    fn local_value(&mut self, name: Node<'_>) -> Option<Type> {
        let local = self.local(name_text(name, self.source))?;
        self.refer_local(local, name.start_byte(), Position::of(name));
        Some(self.locals[local].ty.clone())
    }

    fn can_be_hidden_local(&self, name: &str) -> bool {
        self.is_broken && self.possible_locals.contains(name)
    }

    /// Recovers possible project references left unresolved by the typed traversal.
    fn add_unsettled_names(&mut self, root: Node<'_>) {
        // This pass visits even punctuation. Classify the grammar's
        // kinds once so unrelated nodes need no string comparisons or source spans.
        #[derive(Clone, Copy)]
        enum Kind {
            Name,
            Interpolation,
            Block,
            Quote,
            Error,
        }
        static KINDS: LazyLock<KindTable<Kind>> = LazyLock::new(|| {
            KindTable::new(frigg_grammar_blood::LANGUAGE.into(), |kind| match kind {
                "identifier" | "raw_identifier" => Some(Kind::Name),
                "interpolation_name" => Some(Kind::Interpolation),
                "block_string" => Some(Kind::Block),
                "quote_expr" => Some(Kind::Quote),
                "ERROR" => Some(Kind::Error),
                _ => None,
            })
        });
        let kinds = &*KINDS;
        let mut nodes = root.descendants();
        let mut skip = 0;
        while let Some(node) = nodes.nth(skip) {
            skip = 0;
            let Some(kind) = kinds.get(node) else {
                continue;
            };
            let range = node.byte_range();
            match kind {
                Kind::Interpolation => self.add_unsettled_word(range.start + 1..range.end),
                Kind::Block => {
                    let places = self.interpolations_in_block(range).into_iter();
                    places.for_each(|place| self.add_unsettled_words(place));
                }
                // `quote_splices` scans generator operands separately. Skip the entire
                // subtree here, even for nested quotes. `descendants` includes this node.
                Kind::Quote => skip = node.descendants().len() - 1,
                Kind::Error if node.is_error() => {
                    skip = node.descendants().len() - 1;
                    self.add_unsettled_words(range);
                }
                Kind::Name if !self.is_settled(range.start) => {
                    self.add_unsettled(range, name_text(node, self.source));
                }
                _ => {}
            }
        }
    }

    /// Scan text directly where the parser omitted identifier nodes.
    fn add_unsettled_words(&mut self, range: Range<usize>) {
        let mut at = range.start;
        while at < range.end {
            let word = self.word_at(at..range.end);
            at = word.end + 1;
            self.add_unsettled_word(word);
        }
    }

    /// Extracts ranges for `total` and `a.b + 1` from the single `"""$total ${a.b + 1}"""` node.
    fn interpolations_in_block(&self, string: Range<usize>) -> Vec<Range<usize>> {
        let bytes = self.source.as_bytes();
        let mut places = Vec::new();
        let mut at = string.start;
        while at < string.end {
            match bytes[at] {
                b'\\' => at += 2,
                b'$' if bytes.get(at + 1) == Some(&b'{') => {
                    let rest = &bytes[at..string.end];
                    let length = rest.iter().position(|byte| *byte == b'}');
                    let end = at + length.unwrap_or(rest.len());
                    places.push(at + 2..end);
                    at = end;
                }
                b'$' => {
                    let name = self.word_at(at + 1..string.end);
                    at = name.end;
                    places.push(name);
                }
                _ => at += 1,
            }
        }
        places
    }

    fn word_at(&self, range: Range<usize>) -> Range<usize> {
        let bytes = self.source.as_bytes()[range.clone()].iter();
        let is_in_word = |byte: &&u8| byte.is_ascii_alphanumeric() || **byte == b'_';
        range.start..range.start + bytes.take_while(is_in_word).count()
    }

    fn position_of(&self, name: &Range<usize>) -> Position {
        let line = self.lines.partition_point(|start| *start <= name.start) - 1;
        Position {
            line: line as u32,
            column: (name.start - self.lines[line]) as u32,
            length: name.len() as u32,
        }
    }

    fn add_unsettled_word(&mut self, word: Range<usize>) {
        if !word.is_empty() && !self.is_settled(word.start) {
            self.add_unsettled(word.clone(), &self.source[word]);
        }
    }

    fn add_unsettled(&mut self, place: Range<usize>, name: &str) {
        if self.project.declares(name) {
            let position = self.position_of(&place);
            self.names.unsettled.push((position, name.into()));
        }
    }
}

impl<'a> Resolver<'a> {
    /// Substitutes type arguments, bounding both the declared and expanded type sizes.
    fn lower(&self, written: &TypeExpr, bindings: &Bindings<'_>) -> Type {
        if !written.is_small() {
            return Type::Unknown;
        }
        self.lower_part(written, bindings).limited()
    }

    fn lower_part(&self, written: &TypeExpr, bindings: &Bindings<'_>) -> Type {
        self.spend(1);
        let all = |parts: &[TypeExpr]| -> Rc<[Type]> {
            parts
                .iter()
                .map(|part| self.lower_part(part, bindings))
                .collect()
        };
        match written {
            TypeExpr::Unknown => Type::Unknown,
            TypeExpr::Name(name, _) => {
                let bound = bindings
                    .parameters
                    .iter()
                    .find(|(known, _)| **known == **name);
                match bound {
                    Some((_, bound)) => bound.clone(),
                    None if bindings.is_own && self.type_parameter(name).is_some() => {
                        Type::Parameter(name.as_ref().into())
                    }
                    None => Type::Unknown,
                }
            }
            TypeExpr::Item(id, arguments) if arguments.is_empty() => self.type_of_item(*id),
            TypeExpr::Item(id, arguments) => Type::Item(*id, all(arguments)),
            TypeExpr::Scalar(name) => Type::Scalar(name),
            TypeExpr::List(element) => Type::List(Rc::new(self.lower_part(element, bindings))),
            TypeExpr::Tuple(parts) => Type::Tuple(all(parts)),
            TypeExpr::Function(parameters, result) => {
                Type::Function(all(parameters), Rc::new(self.lower_part(result, bindings)))
            }
            TypeExpr::SelfType => bindings.self_type.clone(),
        }
    }

    fn bindings_of(&self, item: &'a Item) -> Bindings<'a> {
        Bindings::of(self.project.type_parameters_of(item))
    }

    fn bindings_with(&self, item: &'a Item, arguments: &[Type]) -> Bindings<'a> {
        Bindings::with_arguments(self.project.type_parameters_of(item), arguments)
    }

    /// Resolves `Self` and generic parameters in the current declaration's scope.
    fn lower_own(&self, written: &TypeExpr) -> Type {
        let bindings = Bindings {
            parameters: SmallVec::new(),
            self_type: self.self_type.clone(),
            is_own: true,
        };
        self.lower(written, &bindings)
    }

    /// Infers incomplete generic bindings by matching a declared type against an actual value.
    fn bind(&self, written: &TypeExpr, actual: &Type, bindings: &mut Bindings<'_>) {
        self.spend(1);
        let bind_all = |written: &[TypeExpr], actual: &[Type], bindings: &mut Bindings<'_>| {
            for (written, actual) in written.iter().zip(actual) {
                self.bind(written, actual, bindings);
            }
        };
        let learn = |bound: &mut Type| {
            if !bound.is_complete() && actual.is_known() {
                *bound = actual.clone();
            }
        };
        let is = |id: &ItemId, standard: Option<ItemId>| Some(*id) == standard;
        match (written, actual) {
            (_, Type::Fallible(value, _)) => self.bind(written, value, bindings),
            (TypeExpr::Name(name, _), _) => {
                let mut parameters = bindings.parameters.iter_mut();
                if let Some((_, bound)) = parameters.find(|(known, _)| **known == **name) {
                    learn(bound);
                }
            }
            (TypeExpr::SelfType, _) => learn(&mut bindings.self_type),
            (TypeExpr::Item(id, parts), Type::Item(actual, arguments)) if id == actual => {
                bind_all(parts, arguments, bindings);
            }
            (TypeExpr::Item(id, parts), Type::List(element)) if is(id, self.standard.vec) => {
                bind_all(parts, std::slice::from_ref(element), bindings);
            }
            (TypeExpr::List(element), Type::Item(id, arguments)) if is(id, self.standard.vec) => {
                bind_all(std::slice::from_ref(element), arguments, bindings);
            }
            (TypeExpr::List(written), Type::List(element)) => self.bind(written, element, bindings),
            (TypeExpr::Tuple(parts), Type::Tuple(actual)) => bind_all(parts, actual, bindings),
            (TypeExpr::Function(parameters, result), Type::Function(actual, returned)) => {
                bind_all(parameters, actual, bindings);
                self.bind(result, returned, bindings);
            }
            _ => {}
        }
    }

    /// Initializes unknown type arguments for a struct, enum or alias.
    fn type_of_item(&self, id: ItemId) -> Type {
        let parameters = self.project.type_parameters_of(self.project.item(id));
        Type::Item(id, parameters.map(|_| Type::Unknown).collect())
    }

    /// The type of `Self` in the declaration of a struct, enum or alias.
    fn declared_type(&self, id: ItemId) -> Type {
        let parameters = self.project.type_parameters_of(self.project.item(id));
        let own = parameters.map(|parameter| Type::Parameter(parameter.name.as_ref().into()));
        Type::Item(id, own.collect())
    }

    /// Expands aliases with their arguments, returning `Unknown` at the chain limit.
    fn expand(&self, value: &Type) -> Type {
        let mut value = value.clone();
        for _ in 0..MAX_ALIASES {
            let Type::Item(id, arguments) = &value else {
                return value;
            };
            let item = self.project.item(*id);
            let (ItemKind::Alias, Shape::Type(written)) = (item.kind, &item.shape) else {
                return value;
            };
            let bindings = self.bindings_with(item, arguments);
            value = self.lower(written, &bindings);
        }
        Type::Unknown
    }

    /// First type argument of a recognized wrapper such as `Option<T>`.
    fn argument_of(&self, value: &Type, items: &[Option<ItemId>]) -> Option<Type> {
        match self.expand(value) {
            Type::Item(id, arguments) if items.contains(&Some(id)) => arguments.first().cloned(),
            _ => None,
        }
    }

    /// Infers the element type for iteration or indexing, falling back to `std.Iter` impls.
    fn element_of(&self, value: &Type) -> Type {
        let value = self.expand(value);
        match &value {
            Type::List(element) | Type::Range(element) => (**element).clone(),
            Type::Item(id, arguments)
                if [self.standard.vec, self.standard.set].contains(&Some(*id)) =>
            {
                arguments.first().cloned().unwrap_or(Type::Unknown)
            }
            Type::Item(id, _) => self.iterated_by(*id, &value),
            _ => Type::Unknown,
        }
    }

    /// `T` for a type with `impl std.Iter<T>`.
    fn iterated_by(&self, id: ItemId, value: &Type) -> Type {
        for declared in self.project.impls_for(TypeHead::Item(id)) {
            if self.is_spent() {
                break;
            }
            self.spend(1);
            if let TypeExpr::Item(implemented, arguments) = &declared.implemented
                && Some(*implemented) == self.standard.iter
                && let Some(element) = arguments.first()
            {
                let mut bindings = Bindings::of(self.project.type_parameters_of_impl(declared));
                self.bind(&declared.implementing, value, &mut bindings);
                return self.lower(element, &bindings);
            }
        }
        Type::Unknown
    }

    /// Resolves a field and substitutes the receiver's type arguments into its type.
    fn field_of(&self, value: &Type, name: &str) -> Option<(Target, Type)> {
        let Type::Item(id, arguments) = self.expand(value) else {
            return None;
        };
        let item = self.project.item(id);
        let Shape::Fields(fields) = &item.shape else {
            return None;
        };
        let index = self.index_of_field(fields, name)?;
        let bindings = self.bindings_with(item, &arguments);
        let field_type = self.lower(&fields[index].written_type, &bindings);
        Some((Target::Field(id, index as u32), field_type))
    }

    fn index_of_field(&self, fields: &[Field], name: &str) -> Option<usize> {
        self.index_of(name, fields.iter().map(|field| &*field.name))
    }

    fn variant_of(&self, id: ItemId, name: &str) -> Option<u32> {
        let Shape::Variants(variants) = &self.project.item(id).shape else {
            return None;
        };
        let index = self.index_of(name, variants.iter().map(|variant| &*variant.name))?;
        Some(index as u32)
    }

    /// Resolves shorthand `.name` against the expected enum type.
    fn expected_variant(&self, expected: &Type, name: &str) -> Option<(ItemId, u32)> {
        match self.expand(expected) {
            Type::Item(id, _) => Some((id, self.variant_of(id, name)?)),
            Type::OneOf(types) => {
                let mut found = types
                    .iter()
                    .filter_map(|one| self.expected_variant(one, name));
                let first = found.next()?;
                found.next().is_none().then_some(first)
            }
            _ => None,
        }
    }

    /// Prefer inherent methods for `value.name(..)`, then a unique trait method, then
    /// alias or slice fallback. Built-in namespaces follow the Blood compiler's
    /// `compiler/resolve/dots.blood` and `compiler/def.blood`.
    fn method_of(&self, value: &Type, name: &str) -> Found {
        if name.len() > MAX_NAME_BYTES {
            return Found::Unclear;
        }
        let in_namespace = |namespace: &str| {
            let found = self.project.find(&format!("{namespace}.{name}"));
            match found.item() {
                Some(id) if self.project.item(id).kind != ItemKind::Function => Found::Nothing,
                _ => found,
            }
        };
        let inherent = match value {
            Type::Item(id, _) => in_namespace(&self.project.item(*id).name),
            Type::Scalar("str") => in_namespace("std.text").or_else(|| in_namespace("std.str")),
            Type::Scalar(scalar) => in_namespace(&format!("std.{scalar}")),
            Type::List(element) => match **element {
                Type::Scalar("u8") => in_namespace("std.bytes"),
                _ => Found::Nothing,
            }
            .or_else(|| in_namespace("std.slice"))
            .or_else(|| in_namespace("std.buf")),
            _ => Found::Nothing,
        };
        if inherent != Found::Nothing {
            return inherent;
        }
        let of_trait = self.trait_function(value, name);
        if of_trait.item().is_some() {
            return of_trait;
        }
        let expanded = self.expand(value);
        let found = match value {
            _ if expanded != *value => self.method_of(&expanded, name),
            // A `Vec` can be used where a slice is expected.
            Type::Item(id, arguments) if Some(*id) == self.standard.vec => {
                let element = arguments.first().cloned().unwrap_or(Type::Unknown);
                self.method_of(&Type::List(Rc::new(element)), name)
            }
            _ => Found::Nothing,
        };
        found.or_else(|| of_trait)
    }

    /// Distinct matching methods from derives, trait bounds or explicit impls are ambiguous.
    fn trait_function(&self, value: &Type, name: &str) -> Found {
        let project = self.project;
        let mut found = Found::Nothing;
        let mut consider = |implemented: &TypeExpr| {
            let (TypeExpr::Item(id, _), false) = (implemented, self.is_spent()) else {
                return;
            };
            self.spend(STEPS_PER_TRAIT);
            let function = project.find(&format!("{}.{name}", project.item(*id).name));
            if found == Found::Nothing {
                found = function;
            } else if function != Found::Nothing && function != found {
                found = Found::Unclear;
            }
        };
        let head = match value {
            Type::Item(id, _) => {
                let item = project.item(*id);
                if matches!(item.kind, ItemKind::Struct | ItemKind::Enum) {
                    item.implements.iter().for_each(&mut consider);
                }
                TypeHead::Item(*id)
            }
            Type::Scalar(scalar) => TypeHead::Scalar(scalar),
            Type::List(_) => TypeHead::List,
            Type::Parameter(parameter) => {
                if &**parameter == "Self"
                    && let Some(id) = self.self_trait
                {
                    consider(&TypeExpr::Item(id, Box::default()));
                } else if let Some(parameter) = self.type_parameter(parameter) {
                    parameter.bounds.iter().for_each(&mut consider);
                }
                return found;
            }
            _ => return Found::Nothing,
        };
        project
            .impls_for(head)
            .for_each(|declared| consider(&declared.implemented));
        found
    }

    /// Locals and type parameters shadow project items at the start of a path.
    fn path(&mut self, names: &[Node<'a>], is_called: bool) -> Subject {
        let Some((&head, members)) = names.split_first() else {
            return Subject::Value(Type::Unknown);
        };
        let first = name_text(head, self.source);
        let (start, used) = if let Some(value) = self.local_value(head) {
            (Subject::Value(value), 1)
        } else if self.can_be_hidden_local(first) && !self.has_capitalized_member(names) {
            return self.unresolved_members(members);
        } else if self.refer_type_parameter(head) {
            (Subject::Type(Type::Parameter(first.into())), 1)
        } else {
            let Some((id, used)) = self.resolve_names(names, Place::Value) else {
                return self.unresolved_members(members);
            };
            (self.subject_of_item(id), used)
        };
        let rest = &names[used..];
        rest.iter()
            .enumerate()
            .fold(start, |subject, (index, name)| {
                self.member(subject, *name, is_called && index + 1 == rest.len())
            })
    }

    fn subject_of_item(&self, id: ItemId) -> Subject {
        let item = self.project.item(id);
        match (item.kind, &item.shape) {
            (ItemKind::Function | ItemKind::Implementation, _) => {
                let receiver = None;
                Subject::Function { id, receiver }
            }
            (ItemKind::Const, Shape::Type(written)) => {
                Subject::Value(self.lower(written, &self.bindings_of(item)))
            }
            _ => Subject::Item(id),
        }
    }

    fn value_of(&self, subject: Subject) -> Type {
        match subject {
            Subject::Value(value) => value,
            Subject::Variant(id, _) => self.type_of_item(id),
            Subject::Function { id, receiver } => {
                let item = self.project.item(id);
                let Shape::Function(signature) = &item.shape else {
                    return Type::Unknown;
                };
                let mut bindings = self.bindings_of(item);
                if let Some(receiver) = receiver {
                    // `text.len` without parentheses gives the length.
                    if let Some(own) = signature.parameters.first() {
                        self.bind(own, &receiver, &mut bindings);
                        self.bind(own, &self.expand(&receiver), &mut bindings);
                    }
                    return self.result_of(signature, &bindings);
                }
                if signature.parameters.len() > MAX_TYPE_PARTS as usize {
                    return Type::Unknown;
                }
                let parameters = signature.parameters.iter();
                Type::Function(
                    parameters.map(|part| self.lower(part, &bindings)).collect(),
                    Rc::new(self.lower(&signature.result, &bindings)),
                )
            }
            Subject::Item(_) | Subject::Type(_) => Type::Unknown,
        }
    }

    fn member(&mut self, subject: Subject, name: Node<'a>, is_called: bool) -> Subject {
        let written = name_text(name, self.source);
        match subject {
            Subject::Item(id) => {
                if let Some(variant) = self.variant_of(id, written) {
                    self.record(name, Target::Variant(id, variant));
                    return Subject::Variant(id, variant);
                }
                let owner = self.expand(&self.type_of_item(id));
                if let Type::Item(aliased, _) = owner
                    && aliased != id
                {
                    return self.member(Subject::Item(aliased), name, is_called);
                }
                self.member(Subject::Type(owner), name, is_called)
            }
            Subject::Type(owner) => match self.method_of(&owner, written).item() {
                Some(id) => {
                    self.record(name, Target::Item(id));
                    let receiver = None;
                    Subject::Function { id, receiver }
                }
                None => self.unresolved_members(&[name]),
            },
            subject => {
                let value = self.value_of(subject).value();
                self.member_of_value(value, name, is_called)
            }
        }
    }

    fn member_of_value(&mut self, value: Type, name: Node<'a>, is_called: bool) -> Subject {
        let written = name_text(name, self.source);
        if let (Type::Tuple(parts), Ok(index)) = (self.expand(&value), written.parse::<usize>()) {
            return Subject::Value(parts.get(index).cloned().unwrap_or(Type::Unknown));
        }
        let field = self.field_of(&value, written);
        let method = || self.method_of(&value, written).item();
        // `line.total()` calls a method even if a field has the same name.
        let method = if is_called || field.is_none() {
            method()
        } else {
            None
        };
        if let Some(id) = method {
            self.record(name, Target::Item(id));
            let receiver = Some(value);
            return Subject::Function { id, receiver };
        }
        if let Some((target, field_type)) = field {
            self.record(name, target);
            return Subject::Value(field_type);
        }
        // The compiler gives every type `clone`.
        if is_called && written == "clone" && value.is_known() {
            self.settle(name);
            self.add_outside(Position::of(name), written);
            return Subject::Value(Type::Function(Rc::new([]), Rc::new(value)));
        }
        self.unresolved_members(&[name])
    }

    /// Fields and library methods need not appear in the project name table. Keep each
    /// unresolved member open so navigation cannot substitute the enclosing function.
    fn unresolved_members(&mut self, names: &[Node<'_>]) -> Subject {
        for &name in names {
            // A failed path lookup may already have classified the path as external.
            if !is_name(&name) || self.is_settled(name.start_byte()) {
                continue;
            }
            self.settle(name);
            let written = name_text(name, self.source);
            self.names
                .unsettled
                .push((Position::of(name), written.into()));
        }
        Subject::Value(Type::Unknown)
    }
}

impl<'a> Resolver<'a> {
    fn value(&mut self, node: Node<'a>, expected: &Type) -> Type {
        self.expression(node, expected).value()
    }

    fn expression(&mut self, node: Node<'a>, expected: &Type) -> Type {
        let own_locals = self.locals.len();
        let found = self.condition(node, expected);
        self.locals.truncate(own_locals);
        found
    }

    /// Unlike [`Self::expression`], retains `is` bindings for subsequent conditions.
    fn condition(&mut self, node: Node<'a>, expected: &Type) -> Type {
        if self.depth == MAX_DEPTH || self.is_spent() {
            return Type::Unknown;
        }
        self.depth += 1;
        let found = self.type_of(node, expected);
        self.depth -= 1;
        found.limited()
    }

    fn type_of(&mut self, node: Node<'a>, expected: &Type) -> Type {
        match node.kind() {
            "primary" => match node.children().next() {
                Some(child) => self.condition(child, expected),
                None => Type::Unknown,
            },
            "path" | "member_expr" | "applied_member_expr" | "implicit_variant" => {
                let (subject, arguments) = self.subject(node, false, expected);
                match (subject, expected) {
                    (Subject::Variant(id, _), _) if !arguments.is_empty() => {
                        Type::Item(id, arguments.into())
                    }
                    (Subject::Variant(id, _), Type::Item(wanted, _)) if id == *wanted => {
                        expected.clone()
                    }
                    (subject, _) => self.value_of(subject),
                }
            }
            "self" => self.local_value(node).unwrap_or(Type::Unknown),
            "applied_expr" => {
                let value = node.child_by_field_name("value");
                let found = value.map_or(Type::Unknown, |value| self.value(value, expected));
                self.type_argument_names(node);
                found
            }
            "string" => {
                self.interpolations(node);
                Type::Scalar("str")
            }
            "tagged_string" => self.tagged_string(node).unwrap_or(Type::Unknown),
            "raw_string" => Type::Scalar("str"),
            "block_string" => {
                for place in self.interpolations_in_block(node.byte_range()) {
                    if !place.is_empty() && self.word_at(place.clone()) == place {
                        self.interpolated_name(place);
                    }
                }
                Type::Scalar("str")
            }
            "bytes_string" => Type::List(Rc::new(Type::Scalar("u8"))),
            "boolean" => Type::Scalar("bool"),
            "unit" => Type::Tuple(Rc::new([])),
            "number" | "char" => self.literal(node, expected),
            "list_expr" | "repeat_expr" => self.list(node, expected),
            "tuple_expr" => self.tuple(node, expected),
            "call_expr" | "generic_call_expr" | "call_block_expr" => self.call(node, expected),
            "construct_expr" => self.construct(&parts(node).collect::<Vec<_>>(), expected),
            "index_expr" => self.index(node),
            "question_expr" => self.question(node),
            "binary_expr" => self.binary(node, expected),
            "unary_expr" => {
                let operand = parts(node).next();
                let found = operand.map(|operand| self.condition(operand, expected));
                found.unwrap_or(Type::Unknown)
            }
            "assignment_expr" => self.assignment(node),
            "catch_expr" | "try_expr" => self.catch(node, expected),
            "try_result_expr" => self.try_result(node),
            "if_expr" => self.if_else(node, expected),
            "match_expr" => self.match_arms(node, expected),
            "loop_expr" => self.stateful_loop(node, expected),
            "while_expr" => {
                let own_locals = self.locals.len();
                if let Some(condition) = node.child_by_field_name("condition") {
                    self.condition(condition, &Type::Scalar("bool"));
                }
                self.loop_body(node);
                self.locals.truncate(own_locals);
                Type::Tuple(Rc::new([]))
            }
            "for_expr" => {
                let own_locals = self.locals.len();
                if let Some(source) = node.child_by_field_name("iterable") {
                    let source = self.value(source, &Type::Unknown);
                    self.loop_pattern(node, &source);
                }
                self.loop_body(node);
                self.locals.truncate(own_locals);
                if let Some(otherwise) = node.child_by_field_name("else") {
                    self.value(otherwise, expected);
                }
                Type::Unknown
            }
            "fail_expr" => {
                // An explicit failure can differ from both `?` and the caller's `fails`.
                self.propagated = None;
                let failures = self.failures.clone();
                self.inner_values(node, &failures);
                Type::Unknown
            }
            "return_expr" => {
                let result = self.result.clone();
                self.inner_values(node, &result);
                Type::Unknown
            }
            "break_expr" => {
                let wanted = self
                    .loops
                    .last()
                    .map_or(Type::Unknown, |around| around.result.clone());
                for value in parts(node) {
                    let found = self.value(value, &wanted);
                    if let Some(around) = self.loops.last_mut()
                        && !around.result.is_complete()
                        && found.is_known()
                    {
                        around.result = found;
                    }
                }
                Type::Unknown
            }
            "continue_expr" => {
                for (index, argument) in parts(node).enumerate() {
                    let state = self
                        .loops
                        .last()
                        .and_then(|around| around.states.get(index));
                    let wanted = state.cloned().unwrap_or(Type::Unknown);
                    self.argument(argument, &wanted);
                }
                Type::Unknown
            }
            "closure" => self.closure(node, expected),
            "block" if is_closure(node) => self.closure(node, expected),
            "block" => self.block(node, expected),
            "cast_expr" => {
                let children = parts(node).collect::<Vec<_>>();
                for child in &children {
                    if is_type(child) {
                        self.type_names(*child);
                    } else {
                        self.value(*child, &Type::Unknown);
                    }
                }
                let written = children.into_iter().rev().find(is_type);
                written.map_or(Type::Unknown, |written| self.written_type(written))
            }
            "provide_expr" | "scope_expr" | "with_timeout_expr" => {
                let body = node.child_by_field_name("body");
                for child in parts(node) {
                    if Some(child) != body && !is_name(&child) {
                        self.value(child, &Type::Unknown);
                    }
                }
                body.map_or(Type::Unknown, |body| self.value(body, expected))
            }
            "quote_expr" => {
                self.quote_splices(node);
                Type::Unknown
            }
            // Outside a template, `$name` is a hole, not a read of `name`.
            "dollar_hole" => {
                self.settle_field(node, "name");
                Type::Unknown
            }
            _ => {
                self.inner_values(node, &Type::Unknown);
                Type::Unknown
            }
        }
    }

    /// Walk template syntax without introducing its bindings. Both `$x` and `..$x`
    /// contain a `dollar_hole`; `$(expr)` switches back to ordinary generator code.
    fn quote_splices(&mut self, node: Node<'a>) {
        if self.depth == MAX_DEPTH || self.is_spent() || node.has_error() {
            return;
        }
        self.depth += 1;
        for child in parts(node) {
            match child.kind() {
                "dollar_hole" => {
                    let mut operands = parts(child);
                    let (Some(operand), None) = (operands.next(), operands.next()) else {
                        // `$name: Type` is not a splice.
                        continue;
                    };
                    if is_name(&operand) {
                        self.path(&[operand], false);
                    } else {
                        self.value(operand, &Type::Unknown);
                    }
                    self.add_unsettled_names(operand);
                }
                "quote_expr" => {}
                _ => self.quote_splices(child),
            }
        }
        self.depth -= 1;
    }

    fn inner_values(&mut self, node: Node<'a>, expected: &Type) {
        for child in parts(node) {
            if is_type(&child) {
                self.type_names(child);
            } else if !is_name(&child) {
                self.value(child, expected);
            }
        }
    }

    fn type_argument_names(&mut self, node: Node<'a>) -> Vec<Type> {
        let Some(list) = child_of_kind(node, "type_arguments") else {
            return Vec::new();
        };
        self.type_names(list);
        let types = parts(list).filter(is_type);
        types.map(|written| self.written_type(written)).collect()
    }

    fn literal(&self, node: Node<'a>, expected: &Type) -> Type {
        let written = text(node, self.source);
        let suffix = [
            "u8", "u16", "u32", "u64", "i8", "i16", "i32", "i64", "f32", "f64",
        ]
        .into_iter()
        .find(|suffix| {
            node.kind() == "number" && written.ends_with(suffix) && !written.starts_with("0x")
        });
        match (suffix, expected) {
            (Some(suffix), _) => Type::Scalar(suffix),
            (None, Type::Scalar(scalar)) => Type::Scalar(scalar),
            _ => Type::Unknown,
        }
    }

    fn interpolations(&mut self, string: Node<'a>) {
        for part in parts(string) {
            match part.kind() {
                "interpolation_expression" => self.inner_values(part, &Type::Unknown),
                "interpolation_name" => {
                    let place = part.byte_range();
                    self.interpolated_name(place.start + 1..place.end);
                }
                _ => {}
            }
        }
    }

    /// Resolves `total` in `"at most $total"` without a separate identifier node.
    fn interpolated_name(&mut self, place: Range<usize>) {
        let (source, start) = (self.source, place.start);
        let name = &source[place.clone()];
        if let Some(local) = self.local(name) {
            self.refer_local(local, start, self.position_of(&place));
        } else if !self.can_be_hidden_local(name)
            && let Some(id) = self.project.resolve(self.scope(), name).item()
        {
            self.record_at(start, self.position_of(&place), Target::Item(id));
        }
    }

    fn list(&mut self, node: Node<'a>, expected: &Type) -> Type {
        let wanted = self.element_of(expected);
        let mut children = parts(node).peekable();
        if let Some(first) = children.peek()
            && first.kind() == "comprehension"
        {
            let own_locals = self.locals.len();
            if let Some(source) = first.child_by_field_name("source") {
                let source = self.value(source, &Type::Unknown);
                self.loop_pattern(*first, &source);
            }
            for field in ["end", "filter"] {
                if let Some(part) = first.child_by_field_name(field) {
                    self.condition(part, &Type::Unknown);
                }
            }
            let item = first.child_by_field_name("item");
            let element = item.map_or(Type::Unknown, |item| self.value(item, &wanted));
            self.locals.truncate(own_locals);
            return expected.clone().or(&Type::List(Rc::new(element)));
        }
        let mut element = Type::Unknown;
        for child in children {
            // The first element decides what `.Green` means in `[Color.Red, .Green]`.
            let found = self.value(child, &wanted.clone().or(&element));
            if child.kind() != "spread" && !element.is_complete() {
                element = found.or(&element);
            }
            if node.kind() == "repeat_expr" {
                break;
            }
        }
        if let Some(count) = node.child_by_field_name("count") {
            self.value(count, &Type::Scalar("u64"));
        }
        // `[..]` also builds a `Vec`, a `Map` or a `Set` where one is expected.
        if expected.is_complete() {
            return expected.clone();
        }
        match expected {
            Type::Item(id, _) if Some(*id) == self.standard.vec => {
                Type::Item(*id, Rc::new([element]))
            }
            Type::Item(..) => expected.clone(),
            _ => Type::List(Rc::new(element)),
        }
    }

    fn tuple(&mut self, node: Node<'a>, expected: &Type) -> Type {
        let children = parts(node).collect::<Vec<_>>();
        if let [inner] = children[..] {
            return self.condition(inner, expected);
        }
        let wanted = match self.expand(expected) {
            Type::Tuple(wanted) => wanted,
            _ => Rc::new([]),
        };
        let found = children.into_iter().enumerate().map(|(index, child)| {
            let wanted = wanted.get(index).unwrap_or(&Type::Unknown);
            self.value(child, wanted)
        });
        Type::Tuple(found.collect())
    }

    /// Flattens member expressions that the grammar splits from a dotted path.
    fn path_names(&self, node: Node<'a>) -> Option<Vec<Node<'a>>> {
        let mut members = Vec::new();
        let mut node = node;
        loop {
            match node.kind() {
                "primary" => node = node.children().next()?,
                "member_expr" if members.len() < MAX_PATH_NAMES => {
                    members.push(node.child_by_field_name("property")?);
                    node = node.child_by_field_name("object")?;
                }
                "path" => {
                    let names = parts(node).filter_map(|segment| segment.children().next());
                    return Some(names.chain(members.into_iter().rev()).collect());
                }
                _ => return None,
            }
        }
    }

    /// Resolves the subject and explicit type arguments within the expression budget.
    fn subject(
        &mut self,
        node: Node<'a>,
        is_called: bool,
        expected: &Type,
    ) -> (Subject, Vec<Type>) {
        if self.depth == MAX_DEPTH || self.is_spent() {
            return (Subject::Value(Type::Unknown), Vec::new());
        }
        self.depth += 1;
        let found = self.find_subject(node, is_called, expected);
        self.depth -= 1;
        found
    }

    fn find_subject(
        &mut self,
        node: Node<'a>,
        is_called: bool,
        expected: &Type,
    ) -> (Subject, Vec<Type>) {
        if let Some(names) = self.path_names(node) {
            return (self.path(&names, is_called), Vec::new());
        }
        match node.kind() {
            "primary" => match node.children().next() {
                Some(child) => self.subject(child, is_called, expected),
                None => (Subject::Value(Type::Unknown), Vec::new()),
            },
            "self_type" => (Subject::Type(self.self_type.clone()), Vec::new()),
            "implicit_variant" => {
                let name = parts(node).next();
                let subject = name.map(|name| match &self.split_receiver {
                    Some((dot, receiver)) if *dot == node.start_byte() => {
                        self.member_of_value(receiver.clone(), name, is_called)
                    }
                    _ => self.implicit(name, is_called, expected),
                });
                (subject.unwrap_or(Subject::Value(Type::Unknown)), Vec::new())
            }
            "member_expr" | "applied_member_expr" => {
                let (Some(object), Some(property)) = (
                    node.child_by_field_name("object"),
                    node.child_by_field_name("property"),
                ) else {
                    return (Subject::Value(Type::Unknown), Vec::new());
                };
                let (object, of_object) = self.subject(object, false, &Type::Unknown);
                let mut arguments = self.type_argument_names(node);
                let subject = self.member(object, property, is_called);
                // `Slot<Line>.Empty` is the same as `Slot.Empty<Line>`.
                if matches!(subject, Subject::Variant(..)) && arguments.is_empty() {
                    arguments = of_object;
                }
                (subject, arguments)
            }
            "applied_head" => {
                let function = parts(node).next();
                let subject = function.map(|function| self.subject(function, is_called, expected));
                let arguments = self.type_argument_names(node);
                let (subject, _) = subject.unwrap_or((Subject::Value(Type::Unknown), Vec::new()));
                (subject, arguments)
            }
            _ => (Subject::Value(self.value(node, expected)), Vec::new()),
        }
    }

    /// `.Paid`, or `.new(..)` where a type is expected.
    fn implicit(&mut self, name: Node<'a>, is_called: bool, expected: &Type) -> Subject {
        let written = name_text(name, self.source);
        if let Some((id, variant)) = self.expected_variant(expected, written) {
            self.record(name, Target::Variant(id, variant));
            return Subject::Variant(id, variant);
        }
        if is_called && !starts_uppercase(written) && expected.is_known() {
            return self.member(Subject::Type(expected.clone()), name, is_called);
        }
        Subject::Value(Type::Unknown)
    }

    fn call(&mut self, node: Node<'a>, expected: &Type) -> Type {
        let Some(mut function) = node.child_by_field_name("function") else {
            return Type::Unknown;
        };
        let mut call = node;
        let mut trailing_closure = None;
        if node.kind() == "call_block_expr" {
            trailing_closure = node.child_by_field_name("body");
            if matches!(function.kind(), "call_expr" | "generic_call_expr") {
                call = function;
                function = match call.child_by_field_name("function") {
                    Some(function) => function,
                    None => return Type::Unknown,
                };
            }
        }
        let written = parts(call)
            .filter(|child| child.kind() == "argument")
            .collect();
        let arguments = Arguments {
            written,
            trailing_closure,
        };
        let receiver = self.receiver_local(function);
        let (subject, mut type_arguments) = self.subject(function, true, expected);
        if call.kind() == "generic_call_expr" {
            type_arguments = self.type_argument_names(call);
        }
        match subject {
            Subject::Function {
                id,
                receiver: value,
            } => self.call_function(id, value, receiver, &type_arguments, arguments, expected),
            Subject::Variant(id, variant) => {
                self.build_variant(id, variant, &type_arguments, arguments, expected)
            }
            Subject::Item(id) => {
                let item = self.project.item(id);
                if let Shape::Fields(fields) = &item.shape {
                    let bindings = self.bindings_of(item);
                    for (index, argument) in arguments.written.iter().enumerate() {
                        let field = fields.get(index);
                        let wanted = field.map(|field| self.lower(&field.written_type, &bindings));
                        self.argument(*argument, &wanted.unwrap_or(Type::Unknown));
                    }
                } else {
                    self.other_arguments(&arguments, &[]);
                }
                Type::Item(id, type_arguments.into())
            }
            Subject::Value(Type::Function(parameters, result)) => {
                self.other_arguments(&arguments, &parameters);
                (*result).clone()
            }
            Subject::Value(_) | Subject::Type(_) => {
                self.other_arguments(&arguments, &[]);
                Type::Unknown
            }
        }
    }

    /// `html"<p>"` calls `html.begin`, then `finish` on the builder, following the Blood
    /// compiler's `expr_tagged_format_wrapped` in `compiler/resolve/literal.blood`.
    fn tagged_string(&mut self, node: Node<'a>) -> Option<Type> {
        let any = &Type::Unknown;
        self.value(node.child_by_field_name("string")?, any);
        let names = self.path_names(node.child_by_field_name("tag")?)?;
        let mut begin = String::new();
        for name in &names {
            begin.push_str(name_text(*name, self.source));
            begin.push('.');
        }
        begin.push_str("begin");
        let begin = self.project.resolve(self.scope(), &begin).item()?;
        let (tag, namespace) = names.split_last()?;
        namespace.iter().for_each(|name| self.settle(*name));
        self.record(*tag, Target::Item(begin));
        let no_arguments = Arguments::default();
        let builder = self.call_function(begin, None, None, &[], no_arguments, any);
        let finish = self.method_of(&builder, "finish").item()?;
        let no_arguments = Arguments::default();
        Some(self.call_function(finish, Some(builder), None, &[], no_arguments, any))
    }

    /// Only a direct local receiver can acquire missing type arguments from a method call.
    fn receiver_local(&self, function: Node<'a>) -> Option<usize> {
        let names = self.path_names(function)?;
        match names[..] {
            [local, _] => self.local(name_text(local, self.source)),
            _ => None,
        }
    }

    fn other_arguments(&mut self, arguments: &Arguments<'a>, wanted: &[Type]) {
        let written = arguments.written.iter().chain(&arguments.trailing_closure);
        for (index, argument) in written.enumerate() {
            self.argument(*argument, wanted.get(index).unwrap_or(&Type::Unknown));
        }
    }

    fn argument(&mut self, node: Node<'a>, wanted: &Type) -> Type {
        if node.kind() != "argument" {
            return self.value(node, wanted);
        }
        match node.child_by_field_name("value") {
            Some(value) => self.value(value, wanted),
            None => {
                self.inner_values(node, &Type::Unknown);
                Type::Unknown
            }
        }
    }

    fn call_function(
        &mut self,
        id: ItemId,
        receiver: Option<Type>,
        receiver_local: Option<usize>,
        type_arguments: &[Type],
        arguments: Arguments<'a>,
        expected: &Type,
    ) -> Type {
        let item = self.project.item(id);
        let Shape::Function(signature) = &item.shape else {
            return Type::Unknown;
        };
        let mut bindings = self.bindings_with(item, type_arguments);
        let mut parameters = signature.parameters.iter();
        let mut own_parameter = None;
        if let Some(receiver) = &receiver {
            own_parameter = parameters.next();
            if let Some(written) = own_parameter {
                let expanded = self.expand(receiver);
                self.bind(written, receiver, &mut bindings);
                self.bind(written, &expanded, &mut bindings);
            }
        }
        self.bind(&signature.result, expected, &mut bindings);
        let mut closures = Vec::new();
        let written = arguments.written.iter().chain(&arguments.trailing_closure);
        let mut labels: Option<(&TypeExpr, Type)> = None;
        for argument in written {
            if let Some(label) = argument.child_by_field_name("label") {
                // Labels fill the fields of one struct parameter.
                let (_, options) = labels.get_or_insert_with(|| {
                    let written = parameters.next().unwrap_or(&TypeExpr::Unknown);
                    (written, self.lower(written, &bindings))
                });
                let options = options.clone();
                self.labelled(label, *argument, &options);
                continue;
            }
            let Some(written) = parameters.next() else {
                self.argument(*argument, &Type::Unknown);
                continue;
            };
            let value = argument.child_by_field_name("value").unwrap_or(*argument);
            if value.kind() == "closure" || (value.kind() == "block" && is_closure(value)) {
                closures.push((*argument, written));
                continue;
            }
            if arguments.trailing_closure == Some(*argument) {
                closures.push((*argument, written));
                continue;
            }
            let wanted = self.lower(written, &bindings);
            let found = self.argument(*argument, &wanted);
            self.bind(written, &found, &mut bindings);
        }
        // Infer closure parameter types from the other arguments first.
        for (argument, written) in closures {
            let wanted = self.lower(written, &bindings);
            let found = if arguments.trailing_closure == Some(argument) {
                self.closure(argument, &wanted)
            } else {
                self.argument(argument, &wanted)
            };
            self.bind(written, &found, &mut bindings);
        }
        if let (Some(local), Some(written)) = (receiver_local, own_parameter)
            && !self.locals[local].ty.is_complete()
        {
            // `lines.push(line)` supplies the missing element type in `let lines = Vec.new()`.
            let learned = self.lower(written, &bindings);
            if learned.is_complete() {
                self.locals[local].ty = learned;
            }
        }
        self.result_of(signature, &bindings)
    }

    /// Preserves declared fallibility even when none of the failure types resolve.
    fn result_of(&self, signature: &Signature, bindings: &Bindings<'_>) -> Type {
        let result = self.lower(&signature.result, bindings);
        if signature.failures.is_empty() {
            return result;
        }
        let failures = signature.failures.iter();
        let failures = failures.map(|written| self.lower(written, bindings));
        Type::Fallible(Rc::new(result), failures.collect()).limited()
    }

    fn labelled(&mut self, label: Node<'a>, argument: Node<'a>, options: &Type) {
        let field = self.field_of(options, name_text(label, self.source));
        let wanted = match field {
            Some((target, wanted)) => {
                self.record(label, target);
                wanted
            }
            None => {
                self.settle(label);
                Type::Unknown
            }
        };
        self.argument(argument, &wanted);
    }

    fn build_variant(
        &mut self,
        id: ItemId,
        variant: u32,
        type_arguments: &[Type],
        arguments: Arguments<'a>,
        expected: &Type,
    ) -> Type {
        let mut bindings = self.built_bindings(id, type_arguments, expected);
        let fields = self.variant_fields(id, variant);
        let written = arguments.written.iter().chain(&arguments.trailing_closure);
        for (index, argument) in written.enumerate() {
            let Some(field) = fields.get(index) else {
                self.argument(*argument, &Type::Unknown);
                continue;
            };
            let wanted = self.lower(&field.written_type, &bindings);
            let found = self.argument(*argument, &wanted);
            self.bind(&field.written_type, &found, &mut bindings);
        }
        Type::Item(id, bindings.arguments())
    }

    fn built_bindings(&self, id: ItemId, type_arguments: &[Type], expected: &Type) -> Bindings<'a> {
        let arguments = match expected {
            Type::Item(wanted, arguments) if *wanted == id && type_arguments.is_empty() => {
                arguments
            }
            _ => type_arguments,
        };
        self.bindings_with(self.project.item(id), arguments)
    }

    fn variant_fields(&self, id: ItemId, variant: u32) -> &'a [Field] {
        match &self.project.item(id).shape {
            Shape::Variants(variants) => &variants[variant as usize].fields,
            _ => &[],
        }
    }

    /// `Line { sku: "a", ..old }`, also with a variant or `.` in front.
    fn construct(&mut self, children: &[Node<'a>], expected: &Type) -> Type {
        let head = children
            .first()
            .filter(|child| !matches!(child.kind(), "field_initializer"));
        let (subject, type_arguments) = match head {
            Some(head) => self.subject(*head, false, expected),
            None => (Subject::Type(expected.clone()), Vec::new()),
        };
        let (id, fields, variant): (ItemId, &'a [Field], Option<u32>) = match subject {
            Subject::Variant(id, variant) => (id, self.variant_fields(id, variant), Some(variant)),
            Subject::Item(id) => match self.expand(&self.type_of_item(id)) {
                Type::Item(id, _) => (id, self.fields_of_item(id), None),
                _ => (id, &[], None),
            },
            Subject::Type(owner) => match self.expand(&owner) {
                Type::Item(id, _) => (id, self.fields_of_item(id), None),
                _ => return self.unknown_fields(children),
            },
            Subject::Value(_) | Subject::Function { .. } => return self.unknown_fields(children),
        };
        let mut bindings = self.built_bindings(id, &type_arguments, expected);
        for &initializer in children {
            if initializer.kind() != "field_initializer" {
                continue;
            }
            let Some(name) = initializer.child_by_field_name("name") else {
                let whole = Type::Item(id, bindings.arguments());
                self.spread(initializer, &whole);
                continue;
            };
            let written = name_text(name, self.source);
            let index = self.index_of_field(fields, written);
            let wanted = index.map_or(Type::Unknown, |index| {
                self.lower(&fields[index].written_type, &bindings)
            });
            if let Some(index) = index {
                self.record(name, field_target(id, variant, index));
            }
            let found = match initializer.child_by_field_name("value") {
                Some(value) => {
                    if index.is_none() {
                        self.unresolved_members(&[name]);
                    }
                    self.value(value, &wanted)
                }
                // `Row { next }` both names the field and reads the local.
                None => self.local_value(name).unwrap_or(Type::Unknown),
            };
            if let Some(index) = index {
                self.bind(&fields[index].written_type, &found, &mut bindings);
            }
        }
        Type::Item(id, bindings.arguments())
    }

    fn fields_of_item(&self, id: ItemId) -> &'a [Field] {
        match &self.project.item(id).shape {
            Shape::Fields(fields) => fields,
            _ => &[],
        }
    }

    fn spread(&mut self, initializer: Node<'a>, whole: &Type) {
        for spread in parts(initializer) {
            for value in parts(spread) {
                self.value(value, whole);
            }
        }
    }

    fn unknown_fields(&mut self, children: &[Node<'a>]) -> Type {
        for initializer in children {
            if initializer.kind() == "field_initializer" {
                if let Some(value) = initializer.child_by_field_name("value") {
                    if let Some(name) = initializer.child_by_field_name("name") {
                        self.unresolved_members(&[name]);
                    }
                    self.value(value, &Type::Unknown);
                } else if let Some(name) = initializer.child_by_field_name("name") {
                    self.local_value(name);
                } else {
                    self.spread(*initializer, &Type::Unknown);
                }
            }
        }
        Type::Unknown
    }

    fn index(&mut self, node: Node<'a>) -> Type {
        let object = node.child_by_field_name("object");
        let object = object.map_or(Type::Unknown, |object| self.value(object, &Type::Unknown));
        let index = node.children_by_field_name("index");
        let index = index.collect::<Vec<_>>();
        let mut is_range = false;
        for part in index {
            is_range |= matches!(part.kind(), ".." | "spread");
            if part.is_named() {
                let found = self.value(part, &Type::Unknown);
                is_range |= matches!(found, Type::Range(_));
            }
        }
        if !is_range {
            return match self.expand(&object) {
                Type::Item(id, _) if Some(id) != self.standard.vec => Type::Unknown,
                object => self.element_of(&object),
            };
        }
        match self.expand(&object) {
            Type::Scalar("str") => Type::Scalar("str"),
            object => Type::List(Rc::new(self.element_of(&object))),
        }
    }

    /// `value?` passes a failure on, or leaves early with `.None` or `.Err(e)`.
    fn question(&mut self, node: Node<'a>) -> Type {
        let Some(operand) = parts(node).next() else {
            return Type::Unknown;
        };
        let found = self.expression(operand, &Type::Unknown);
        match &found {
            Type::Fallible(_, failures) => self.propagate(failures),
            Type::Unknown => self.propagated = None,
            _ => {}
        }
        self.unwrapped(found)
    }

    /// Only identical failure sets can supply a unique type across multiple calls.
    fn propagate(&mut self, failures: &Rc<[Type]>) {
        if let Some(previous) = &self.propagated {
            self.propagated =
                (previous.is_empty() || previous == failures).then(|| Rc::clone(failures));
        }
    }

    /// Infers the success type for `operand?` and `operand ?? default`.
    fn unwrapped(&self, operand: Type) -> Type {
        let shaped = [self.standard.option, self.standard.result];
        match operand {
            // With no known failure, `?` might unwrap the returned `Option` or `Result` instead.
            Type::Fallible(value, failures) if !failures.iter().any(Type::is_known) => {
                match self.argument_of(&value, &shaped) {
                    Some(_) => Type::Unknown,
                    None => (*value).clone(),
                }
            }
            Type::Fallible(value, _) => (*value).clone(),
            value => self.argument_of(&value, &shaped).unwrap_or(Type::Unknown),
        }
    }

    fn binary(&mut self, node: Node<'a>, expected: &Type) -> Type {
        let (Some(left), Some(right)) = (
            node.child_by_field_name("left"),
            node.child_by_field_name("right"),
        ) else {
            self.inner_values(node, &Type::Unknown);
            return Type::Unknown;
        };
        let operator = node
            .children()
            .find(|child| !child.is_named())
            .map_or("", |operator| operator.kind());
        let boolean = Type::Scalar("bool");
        match operator {
            "is" => {
                let value = self.value(left, &Type::Unknown);
                self.pattern(right, &value, Binds::Destructure);
                boolean
            }
            "&&" => {
                self.condition(left, &boolean);
                self.condition(right, &boolean);
                boolean
            }
            "||" => {
                // The right side runs on false, so only a negated pattern can supply bindings.
                let own_locals = self.locals.len();
                self.condition(left, &boolean);
                if left.kind() != "unary_expr" {
                    self.locals.truncate(own_locals);
                }
                self.condition(right, &boolean);
                self.locals.truncate(own_locals);
                boolean
            }
            "??" => {
                let operand = self.expression(left, &Type::Unknown);
                let wanted = self.unwrapped(operand).or(expected);
                let default = self.value(right, &wanted);
                if wanted.is_complete() {
                    wanted
                } else {
                    default.or(&wanted)
                }
            }
            "==" | "!=" | "<" | "<=" | ">" | ">=" => {
                let value = self.value(left, &Type::Unknown);
                self.value(right, &value);
                boolean
            }
            ".." | "..=" => {
                let start = self.value(left, &Type::Unknown);
                let end = self.value(right, &start);
                Type::Range(Rc::new(end.or(&start)))
            }
            _ => {
                let value = self.value(left, expected);
                let other = self.value(right, &value);
                value.or(&other)
            }
        }
    }

    fn assignment(&mut self, node: Node<'a>) -> Type {
        let (Some(left), Some(right)) = (
            node.child_by_field_name("left"),
            node.child_by_field_name("right"),
        ) else {
            return Type::Unknown;
        };
        let wanted = self.value(left, &Type::Unknown);
        let found = self.value(right, &wanted);
        if !wanted.is_complete()
            && found.is_complete()
            && let Some(names) = self.path_names(left)
            && let [name] = names[..]
            && let Some(local) = self.local(name_text(name, self.source))
        {
            self.locals[local].ty = found;
        }
        Type::Tuple(Rc::new([]))
    }

    /// `value catch { Bad => .. }` and `try { .. } catch { .. }`.
    fn catch(&mut self, node: Node<'a>, expected: &Type) -> Type {
        let guarded = node.child_by_field_name(match node.kind() {
            "try_expr" => "body",
            _ => "value",
        });
        // `?` consumes the failure channel before a block yields its success type.
        let outer = self.propagated.replace(Rc::new([]));
        let guarded = guarded.map_or(Type::Unknown, |value| self.expression(value, expected));
        if let Type::Fallible(_, failures) = &guarded {
            self.propagate(failures);
        }
        let failures = std::mem::replace(&mut self.propagated, outer).unwrap_or_default();
        let raised = match &failures[..] {
            [one] if one.is_known() => one.clone(),
            _ => Type::OneOf(failures),
        };
        let wanted = guarded.value().or(expected);
        let handled = self.arms(node, "catch_arm", &raised, &wanted);
        wanted.or(&handled)
    }

    fn try_result(&mut self, node: Node<'a>) -> Type {
        let Some(operand) = node.child_by_field_name("operand") else {
            return Type::Unknown;
        };
        match (
            self.expression(operand, &Type::Unknown),
            self.standard.result,
        ) {
            (Type::Fallible(value, failures), Some(result)) => {
                let failure = match &failures[..] {
                    [one] => one.clone(),
                    _ => Type::Unknown,
                };
                Type::Item(result, Rc::new([(*value).clone(), failure]))
            }
            _ => Type::Unknown,
        }
    }

    fn if_else(&mut self, node: Node<'a>, expected: &Type) -> Type {
        let own_locals = self.locals.len();
        if let Some(condition) = node.child_by_field_name("condition") {
            self.condition(condition, &Type::Scalar("bool"));
        }
        let then = node.child_by_field_name("then");
        let found = then.map_or(Type::Unknown, |then| self.value(then, expected));
        self.locals.truncate(own_locals);
        // A block or another `if`.
        let mut after_then = node.children().skip_while(|child| child.kind() != "else");
        let otherwise = after_then.find(|child| child.is_named() && !child.is_extra());
        let wanted = found.or(expected);
        match otherwise {
            Some(otherwise) => {
                let other = self.value(otherwise, &wanted);
                if wanted.is_complete() {
                    wanted
                } else {
                    other.or(&wanted)
                }
            }
            None => Type::Tuple(Rc::new([])),
        }
    }

    fn match_arms(&mut self, node: Node<'a>, expected: &Type) -> Type {
        let value = node.child_by_field_name("value");
        let value = value.map_or(Type::Unknown, |value| self.value(value, &Type::Unknown));
        self.arms(node, "match_arm", &value, expected)
    }

    fn arms(&mut self, node: Node<'a>, kind: &str, matched: &Type, expected: &Type) -> Type {
        let mut result = expected.clone();
        for arm in parts(node) {
            if arm.kind() != kind {
                continue;
            }
            let own_locals = self.locals.len();
            if let Some(pattern) = arm.child_by_field_name("pattern") {
                self.pattern(pattern, matched, Binds::Destructure);
            }
            if let Some(guard) = arm.child_by_field_name("guard") {
                self.condition(guard, &Type::Scalar("bool"));
            }
            if let Some(value) = arm.child_by_field_name("value") {
                let found = self.value(value, &result);
                if !result.is_complete() {
                    result = found.or(&result);
                }
            } else if has_token(arm, "?") {
                // A rethrow can add another failure to the enclosing guard.
                self.propagated = None;
            }
            self.locals.truncate(own_locals);
        }
        result
    }

    fn stateful_loop(&mut self, node: Node<'a>, expected: &Type) -> Type {
        let own_locals = self.locals.len();
        let mut states = Vec::new();
        for state in parts(node) {
            if state.kind() != "loop_state" {
                continue;
            }
            let written = self.annotation(state, "type");
            let value = state.child_by_field_name("value");
            let found = value.map_or(Type::Unknown, |value| self.value(value, &written));
            let state_type = written.or(&found);
            states.push(state_type.clone());
            if let Some(name) = state.child_by_field_name("name") {
                self.declare(name, state_type, ScipSymbolKind::Variable);
            }
        }
        self.loops.push(Loop {
            states,
            result: expected.clone(),
        });
        if let Some(body) = node.child_by_field_name("body") {
            self.value(body, &Type::Unknown);
        }
        let around = self.loops.pop();
        self.locals.truncate(own_locals);
        around.map_or(Type::Unknown, |around| around.result)
    }

    fn loop_body(&mut self, node: Node<'a>) {
        self.loops.push(Loop {
            states: Vec::new(),
            result: Type::Unknown,
        });
        if let Some(body) = node.child_by_field_name("body") {
            self.value(body, &Type::Unknown);
        }
        self.loops.pop();
    }

    fn loop_pattern(&mut self, node: Node<'a>, source: &Type) {
        let written = self.annotation(node, "type");
        let element = written.or(&self.element_of(source));
        if let Some(pattern) = node.child_by_field_name("pattern") {
            self.pattern(pattern, &element, Binds::All);
        }
    }

    /// `{ line => .. }`, `{ => .. }`, `|line| ..`, or the block after `retry()`.
    fn closure(&mut self, node: Node<'a>, expected: &Type) -> Type {
        let (wanted, wanted_result) = match expected {
            Type::Function(parameters, result) => (parameters.clone(), (**result).clone()),
            _ => (Rc::new([]) as Rc<[Type]>, Type::Unknown),
        };
        let own_locals = self.locals.len();
        let mut parameters = Vec::new();
        for list in parts(node) {
            match list.kind() {
                "closure_parameter" => {
                    let written = self.annotation(list, "type");
                    let position = parameters.len();
                    let declared = written.or(wanted.get(position).unwrap_or(&Type::Unknown));
                    if let Some(name) = list.child_by_field_name("name") {
                        self.declare(name, declared.clone(), ScipSymbolKind::Parameter);
                    }
                    parameters.push(declared);
                }
                "block_params" => {
                    let mut names: Vec<(Node<'a>, Option<Node<'a>>)> = Vec::new();
                    for child in list.children() {
                        if is_name(&child) {
                            names.push((child, None));
                        } else if is_type(&child)
                            && let Some((_, written)) = names.last_mut()
                        {
                            *written = written.or(Some(child));
                        }
                    }
                    for (name, written) in names {
                        let written = written.map_or(Type::Unknown, |written| {
                            self.type_names(written);
                            self.written_type(written)
                        });
                        let position = parameters.len();
                        let declared = written.or(wanted.get(position).unwrap_or(&Type::Unknown));
                        self.declare(name, declared.clone(), ScipSymbolKind::Parameter);
                        parameters.push(declared);
                    }
                }
                _ => {}
            }
        }
        let result = self.annotation(node, "return").or(&wanted_result);
        let outer_result = std::mem::replace(&mut self.result, result.clone());
        let outer_loops = std::mem::take(&mut self.loops);
        let outer_propagated = self.propagated.take();
        let found = match node.child_by_field_name("body") {
            Some(body) => self.value(body, &result),
            None => self.block(node, &result),
        };
        self.propagated = outer_propagated;
        self.loops = outer_loops;
        self.result = outer_result;
        self.locals.truncate(own_locals);
        let result = if result.is_complete() {
            result
        } else {
            found.or(&result)
        };
        Type::Function(parameters.into(), Rc::new(result))
    }

    fn block(&mut self, node: Node<'a>, expected: &Type) -> Type {
        let own_locals = self.locals.len();
        let mut statements = node
            .children()
            .filter(|child| child.kind() == "statement")
            .peekable();
        let mut result = Type::Tuple(Rc::new([]));
        while let Some(statement) = statements.next() {
            let Some(inner) = statement.children().next() else {
                continue;
            };
            if inner.kind() == "assert_expr" {
                let mut rest = statements.clone();
                if let Some((path, tail)) = self.split_assertion(inner, &mut rest) {
                    statements = rest;
                    let receiver = self.construct(&[path], &Type::Unknown);
                    let outer = self.split_receiver.replace((tail.start_byte(), receiver));
                    self.value(tail, &Type::Unknown);
                    self.split_receiver = outer;
                    result = Type::Unknown;
                    continue;
                }
            }
            result = match inner.kind() {
                "let_statement" => {
                    self.let_binding(inner);
                    Type::Tuple(Rc::new([]))
                }
                _ if statements.peek().is_none() => self.value(inner, expected),
                _ => self.value(inner, &Type::Unknown),
            };
            if has_token(statement, ";") {
                result = Type::Unknown;
            }
        }
        self.locals.truncate(own_locals);
        result
    }

    /// Consecutive assertions can parse as three statements: `assert Row`, `{}` and
    /// `.key.len() == n`. Only rejoin an empty block and an attached leading dot.
    fn split_assertion(
        &self,
        assertion: Node<'a>,
        rest: &mut impl Iterator<Item = Node<'a>>,
    ) -> Option<(Node<'a>, Node<'a>)> {
        let head = child_of_kind(assertion, "primary")?;
        let path = child_of_kind(head, "path")?;
        let empty = child_of_kind(rest.next()?, "block")?;
        let tail = parts(rest.next()?).next()?;
        let gap = self.source.get(path.end_byte()..empty.start_byte())?;
        if assertion.has_error()
            || empty.has_error()
            || tail.has_error()
            || !gap.trim_matches([' ', '\t']).is_empty()
            || is_closure(empty)
            || parts(empty).next().is_some()
            || empty.end_byte() != tail.start_byte()
        {
            return None;
        }
        let mut first = tail
            .descendants()
            .take_while(|node| node.start_byte() == tail.start_byte());
        first
            .any(|node| node.kind() == "implicit_variant")
            .then_some((path, tail))
    }

    fn let_binding(&mut self, node: Node<'a>) {
        if node.has_error() {
            // Recovery may extend `let line = load(id` into a line using the new binding.
            let before_value = text(node, self.source).split('=').next();
            let names = possible_locals(before_value.unwrap_or_default()).into_iter();
            self.locals.extend(names.map(|name| Local {
                name,
                ty: Type::Unknown,
                number: None,
            }));
        }
        let written = self.annotation(node, "type");
        let value = node.child_by_field_name("value");
        let found = value.map_or(Type::Unknown, |value| self.value(value, &written));
        if let Some(otherwise) = node.child_by_field_name("otherwise") {
            self.value(otherwise, &Type::Unknown);
        }
        let bound = written.or(&found);
        let patterns = node.children_by_field_name("pattern");
        for pattern in patterns.collect::<Vec<_>>() {
            let binds = match self.path_names(pattern) {
                Some(_) => Binds::All,
                None => Binds::Destructure,
            };
            self.pattern(pattern, &bound, binds);
        }
    }

    fn pattern(&mut self, node: Node<'a>, matched: &Type, binds: Binds) {
        self.pattern_part(node, matched, Pattern { binds, first: None });
    }

    fn pattern_part(&mut self, node: Node<'a>, matched: &Type, pattern: Pattern<'_>) {
        if self.depth == MAX_DEPTH || self.is_spent() {
            return;
        }
        self.depth += 1;
        self.bind_pattern(node, matched, pattern);
        self.depth -= 1;
    }

    fn bind_pattern(&mut self, node: Node<'a>, matched: &Type, pattern: Pattern<'_>) {
        match node.kind() {
            "primary" => {
                for child in parts(node) {
                    self.pattern_part(child, matched, pattern);
                }
            }
            "path" => {
                let names = self.path_names(node).unwrap_or_default();
                match names[..] {
                    [] => {}
                    [name] => self.lone_name(name, matched, pattern),
                    _ => {
                        self.path(&names, false);
                    }
                }
            }
            "implicit_variant" | "member_expr" | "applied_member_expr" => {
                self.subject(node, false, matched);
            }
            "call_expr" | "generic_call_expr" => {
                if let Some(arguments) = child_of_kind(node, "type_arguments") {
                    self.type_names(arguments);
                }
                let function = node.child_by_field_name("function");
                let subject = function.map(|function| self.pattern_subject(function, matched));
                let fields: &[Field] = match subject {
                    Some(Subject::Variant(id, variant)) => self.variant_fields(id, variant),
                    _ => &[],
                };
                let bindings = self.pattern_bindings(&subject, matched);
                let arguments = parts(node).filter(|child| child.kind() == "argument");
                for (index, argument) in arguments.enumerate() {
                    let field = fields.get(index);
                    let field_type = field.map_or(Type::Unknown, |field| {
                        self.lower(&field.written_type, &bindings)
                    });
                    if let Some(value) = argument.child_by_field_name("value") {
                        self.pattern_part(value, &field_type, pattern);
                    }
                }
            }
            "construct_expr" => self.fields_pattern(node, matched, pattern),
            "binary_expr" if has_token(node, "|") => {
                let start = self.locals.len();
                if let Some(left) = node.child_by_field_name("left") {
                    self.pattern_part(left, matched, pattern);
                }
                // Resolve both sides in the original scope, then expose just the first
                // side's locals to the guard and body. Nested alternatives share the map.
                let locals = self.locals.split_off(start);
                if let Some(right) = node.child_by_field_name("right") {
                    let first = Some(pattern.first.unwrap_or(&locals));
                    self.pattern_part(right, matched, Pattern { first, ..pattern });
                }
                self.locals.extend(locals);
            }
            "binary_expr" => {
                for side in parts(node) {
                    self.value(side, matched);
                }
            }
            "tuple_expr" => {
                let children = parts(node).collect::<Vec<_>>();
                if let [inner] = children[..] {
                    return self.pattern_part(inner, matched, pattern);
                }
                let wanted = match self.expand(matched) {
                    Type::Tuple(wanted) => wanted,
                    _ => Rc::new([]),
                };
                for (index, child) in children.into_iter().enumerate() {
                    let field = wanted.get(index).unwrap_or(&Type::Unknown);
                    self.pattern_part(child, field, pattern);
                }
            }
            "unary_expr" if has_token(node, "move") => {
                for child in parts(node) {
                    self.pattern_part(child, matched, pattern);
                }
            }
            _ => {
                self.value(node, matched);
            }
        }
    }

    fn pattern_local(&mut self, name: Node<'a>, ty: Type, pattern: Pattern<'_>) {
        let Some(first) = pattern.first else {
            return self.declare(name, ty, ScipSymbolKind::Variable);
        };
        let written = name_text(name, self.source);
        if !self.is_settled(name.start_byte())
            && let Some(index) = self.index_of(written, first.iter().map(|local| local.name))
            && let Some(number) = first[index].number
        {
            self.names.alternatives.push((number, Position::of(name)));
        }
        self.settle(name);
    }

    /// Prefer variants of the matched type. When that type is unknown, only a constant
    /// can resolve a capitalized comparison pattern.
    fn lone_name(&mut self, name: Node<'a>, matched: &Type, pattern: Pattern<'_>) {
        let written = name_text(name, self.source);
        if pattern.binds == Binds::All || !starts_uppercase(written) {
            self.pattern_local(name, matched.clone(), pattern);
        } else if let Some((id, variant)) = self.expected_variant(matched, written) {
            self.record(name, Target::Variant(id, variant));
        } else {
            let found = self.project.resolve(self.scope(), written).item();
            let is_constant = found.is_some_and(|id| self.project.item(id).kind == ItemKind::Const);
            if matched.is_known() || is_constant {
                self.resolve_names(&[name], Place::Value);
            }
        }
    }

    /// Pattern constructors such as `Some(v)` can omit the variant's leading dot.
    fn pattern_subject(&mut self, node: Node<'a>, matched: &Type) -> Subject {
        if let Some(names) = self.path_names(node)
            && let [name] = names[..]
            && let Some((id, variant)) =
                self.expected_variant(matched, name_text(name, self.source))
        {
            self.record(name, Target::Variant(id, variant));
            return Subject::Variant(id, variant);
        }
        self.subject(node, false, matched).0
    }

    fn pattern_bindings(&self, subject: &Option<Subject>, matched: &Type) -> Bindings<'a> {
        let id = match subject {
            Some(Subject::Variant(id, _) | Subject::Item(id)) => *id,
            _ => return Bindings::of(std::iter::empty()),
        };
        let item = self.project.item(id);
        match self.expand(matched) {
            Type::Item(actual, arguments) if actual == id => self.bindings_with(item, &arguments),
            _ => self.bindings_of(item),
        }
    }

    fn fields_pattern(&mut self, node: Node<'a>, matched: &Type, pattern: Pattern<'_>) {
        let mut children = parts(node).peekable();
        let head = children
            .peek()
            .filter(|child| child.kind() != "field_initializer");
        let subject = match (head, self.expand(matched)) {
            (Some(head), _) => Some(self.pattern_subject(*head, matched)),
            (None, Type::Item(id, _)) => Some(Subject::Item(id)),
            (None, _) => None,
        };
        let bindings = self.pattern_bindings(&subject, matched);
        let owner: Option<(ItemId, &'a [Field], Option<u32>)> = match subject {
            Some(Subject::Variant(id, variant)) => {
                Some((id, self.variant_fields(id, variant), Some(variant)))
            }
            Some(Subject::Item(id)) => Some((id, self.fields_of_item(id), None)),
            _ => None,
        };
        for initializer in children {
            let Some(name) = initializer
                .child_by_field_name("name")
                .filter(|_| initializer.kind() == "field_initializer")
            else {
                continue;
            };
            let written = name_text(name, self.source);
            let value = initializer.child_by_field_name("value");
            let mut field_type = Type::Unknown;
            if let Some((id, fields, variant)) = owner
                && let Some(index) = self.index_of_field(fields, written)
            {
                field_type = self.lower(&fields[index].written_type, &bindings);
                let target = field_target(id, variant, index);
                if pattern.binds == Binds::Destructure && value.is_none() {
                    // Give `code` in `Error { code, .. }` a local ID before the field settles it.
                    self.pattern_local(name, field_type, pattern);
                    self.record(name, target);
                    continue;
                }
                self.record(name, target);
            }
            match value {
                Some(value) => {
                    self.unresolved_members(&[name]);
                    self.pattern_part(value, &field_type, pattern);
                }
                None => self.pattern_local(name, field_type, pattern),
            }
        }
    }
}

fn field_target(id: ItemId, variant: Option<u32>, index: usize) -> Target {
    match variant {
        Some(variant) => Target::VariantField(id, variant, index as u32),
        None => Target::Field(id, index as u32),
    }
}

/// Whether a block has a header such as `line =>`.
fn is_closure(block: Node<'_>) -> bool {
    has_token(block, "=>")
}
