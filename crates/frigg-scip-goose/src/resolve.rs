//! Links Goose declarations, local references and calls using program-visible candidates.
//! Observed generic receivers can suggest field and method targets. Their references
//! carry open-candidate markers because other specializations may exist.

use std::rc::Rc;

use frigg_scip::{Definition, Key, Name, SymbolKind, Target, View, Writer};
use frigg_syntax::Node;
use rustc_hash::{FxHashMap, FxHashSet};

use crate::Goose;
use crate::builtins;
use crate::calls::{Call, Choice, Rival, choose, passed};
use crate::facts::{list_kind, scalar};
use crate::project::{
    Answer, Argument, FileInfo, FunctionInfo, Import, Parameter, Question, Signature, Space,
    TypeParameter, Within, Witness,
};
use crate::scopes::{Kind, Local, Nested, Scopes};
use crate::syntax::{
    Item, Items, all, broken_variables, declared_names, entries, errors, first_gap, has_gap,
    is_misread, is_name, lost_function, names_at_gaps, parse, split_name, text,
};
use crate::types::{CONVERTED, EXACT, Fit, ListKind, Scalar, Type};

pub fn resolve(path: &str, source: &str, view: &View<'_, Goose>, out: &mut Writer<'_, Goose>) {
    let Some(tree) = parse(source) else {
        // Exhaust the budget to report an unfinished file, not an empty index.
        _ = view.budget().spend(usize::MAX);
        return;
    };
    let root = tree.root_node();
    let mut code = Code {
        source,
        view,
        out,
        file: Name::of(path),
        namespace: "",
        aliases: FxHashMap::default(),
        scopes: Scopes::default(),
        around: None,
        damaged: FxHashSet::default(),
        damaged_around: FxHashSet::default(),
        broken_variables: FxHashMap::default(),
        at_gaps: FxHashMap::default(),
        is_damaged: root.has_error(),
        end: usize::MAX,
        said: FxHashSet::default(),
        locals: Vec::new(),
        functions: FxHashMap::default(),
        generic_parameters: FxHashMap::default(),
        tags: FxHashMap::default(),
        enum_fields: FxHashMap::default(),
        specialization: None,
        copies: FxHashMap::default(),
        owners: FxHashMap::default(),
        pending_fields: Vec::new(),
        body: None,
        blocks: 0,
        level: 0,
    };
    if code.is_damaged {
        code.at_gaps = names_at_gaps(root, source);
    }
    if let Some(Answer::File(info)) = view.ask(Question::File(code.file)) {
        code.file(path, root, info);
    }
    // Leave names skipped by error recovery, depth limits or budget exhaustion open.
    for node in root.descendants() {
        if is_name(node, source) && !code.said.contains(&node.start_byte()) {
            code.out.open(node.byte_range());
        }
    }
}

struct Code<'a, 'v, 'w> {
    source: &'a str,
    view: &'a View<'v, Goose>,
    out: &'a mut Writer<'w, Goose>,
    file: Name,
    namespace: &'a str,
    /// Target and number of `namespace g = image;`
    aliases: FxHashMap<&'a str, (&'a str, u32)>,
    scopes: Scopes<'a>,
    /// Locals hidden from a default expression still shadow other declarations.
    around: Option<Scopes<'a>>,
    /// Potential declarations in damaged parts of this item.
    damaged: FxHashSet<&'a str>,
    /// Names from a possible enclosing function lost during error recovery.
    damaged_around: FxHashSet<&'a str>,
    /// Potential local declarations by name and byte offset.
    broken_variables: FxHashMap<&'a str, Vec<usize>>,
    /// Name offset to gap direction; `true` means the gap precedes the name.
    at_gaps: FxHashMap<usize, bool>,
    /// An extra brace may end a function early and hide its locals.
    is_damaged: bool,
    /// A missed function boundary invalidates subsequent local references.
    end: usize,
    /// Start offsets already handled, excluded from the final open-name pass.
    said: FxHashSet<usize>,
    /// Declaration offsets indexed by local symbol number.
    locals: Vec<usize>,
    /// Top-level generic functions by specialization scope.
    functions: FxHashMap<usize, Key>,
    /// Generic bindings by declaration offset, not the identifier's spelling.
    generic_parameters: FxHashMap<usize, Generic>,
    /// Runtime tags of unaliased enum locals, separate from their declared types.
    tags: FxHashMap<u32, Tag<'a>>,
    /// Static enum constraints by function, receiver binding and direct field.
    enum_fields: FxHashMap<(usize, u32, &'a str), Type>,
    /// Ordinary nested functions capture the same bindings. Generic functions and
    /// trailing blocks can be specialized independently of their surroundings.
    specialization: Option<usize>,
    /// An unannotated copy has its own symbol but shares the source's static type.
    copies: FxHashMap<u32, u32>,
    /// A constraint on `x.a.b` identifies the owner of its suffix, not of `a` or `b`.
    owners: FxHashMap<Receiver, Owner<'a>>,
    pending_fields: Vec<(Receiver, Node<'a>)>,
    /// Direct statement block, absent in deferred or repeated expressions.
    body: Option<Node<'a>>,
    /// Next block ID and current function depth.
    blocks: u32,
    level: u32,
}

/// Specialization and local symbol number, never the receiver's spelling.
type Receiver = (usize, u32);

struct Generic {
    /// Value slot of a `T`/`T&` parameter, type slot of a local constructed as
    /// `T { .. }`, or `None` for an unannotated parameter.
    position: Option<Argument>,
    /// `T&` becomes unknown inside the body but can bind another generic reference.
    is_reference: bool,
}

#[derive(Default)]
struct Owner<'a> {
    /// `None` if only longer paths are constrained; `Some(Unknown)` on conflict.
    ty: Option<Type>,
    fields: FxHashMap<&'a str, Owner<'a>>,
}

struct Tag<'a> {
    block: Node<'a>,
    key: Option<Key>,
    /// An ordinary use can bind a writable reference, even without `&`.
    /// Keep its offset until we recognize a direct write or a by-value case call.
    pending: Option<usize>,
}

fn tag_of(declared: &Type, value: &Type) -> Option<Key> {
    let Type::Variant(variant) = value else {
        return None;
    };
    declared
        .is_same(&Type::Named(variant.of.clone()))
        .then_some(variant.key)
}

struct Head<'a> {
    signature: Rc<Signature>,
    type_parameters: Vec<(&'a str, Local)>,
    parameters: Vec<(Node<'a>, Type)>,
}

enum Matched {
    Value(Type),
    /// Never fall back to an unrelated, globally unique spelling for `match F()`.
    Callback(Option<Key>),
}

enum Callee<'v> {
    Functions {
        all: Vec<Candidate<'v>>,
        rival: Rival,
        /// All candidates, including unresolved alternatives, are external.
        is_outside: bool,
    },
    /// The name already has an occurrence.
    Said,
    BuiltIn,
    /// No program with the file has it in these namespaces.
    Nothing(Within),
    Unclear,
}

struct Candidate<'v> {
    signature: Shared<'v>,
    /// `None` if the project does not declare it.
    target: Option<Target>,
    is_everywhere: bool,
}

enum Shared<'v> {
    Project(&'v FunctionInfo),
    Nested(Rc<Signature>),
}

impl std::ops::Deref for Shared<'_> {
    type Target = Signature;

    fn deref(&self) -> &Signature {
        match self {
            Self::Project(function) => &function.signature,
            Self::Nested(signature) => signature,
        }
    }
}

impl<'a, 'v> Code<'a, 'v, '_> {
    fn text(&self, node: Node<'_>) -> &'a str {
        text(node, self.source)
    }

    fn file(&mut self, path: &'a str, root: Node<'a>, info: &FileInfo) {
        let name = path.rsplit('/').next().unwrap_or(path);
        let name = name.strip_suffix(".goose").unwrap_or(name);
        self.out
            .define(0..0, info.key, Definition::new(name, SymbolKind::Module));
        let found = Items::of(root).all;
        let items = || found.iter().map(|item| item.node);
        self.define_items(items(), info);
        let mut imports = info.imports.iter();
        for item in items() {
            let Some(name) = item
                .child_by_field_name("name")
                .or(item.child_by_field_name("path"))
            else {
                continue;
            };
            match item.kind() {
                "namespace_declaration" => {
                    self.namespace = self.text(name);
                    self.said.insert(name.start_byte());
                    let text = self.text(name);
                    let namespace = Question::Namespace {
                        file: self.file,
                        name: Name::of(text),
                    };
                    match self.view.ask(namespace) {
                        Some(Answer::Namespace(info)) if !info.is_outside => {
                            let definition = Definition::new(text, SymbolKind::Namespace);
                            self.out.define(name.byte_range(), info.key, definition);
                        }
                        _ => self.out.open(name.byte_range()),
                    }
                }
                "namespace_alias" => {
                    let number = self.define_local(name, SymbolKind::Namespace, &Type::Unknown);
                    if let Some(target) = item.child_by_field_name("target") {
                        self.namespace_name(target);
                        let alias = (self.text(target), number);
                        self.aliases.entry(self.text(name)).or_insert(alias);
                    }
                }
                "import_declaration" => {
                    let parts = name.named_children().map(|part| part.start_byte());
                    self.said.extend(parts);
                    match imports.next() {
                        Some(Import::File(key)) => self.out.refer(name.byte_range(), *key),
                        Some(Import::Outside) if !item.has_error() => {
                            self.out.outside(name.byte_range())
                        }
                        _ => self.out.open(name.byte_range()),
                    }
                }
                _ => {}
            }
        }
        let namespace = self.namespace;
        let errors = errors(root).collect::<Vec<_>>();
        // Include errors between the opening brace and the last enclosed item.
        let mut around = 0..0;
        for Item { node: item, inside } in &found {
            let end = errors.partition_point(|error| error.start_byte() <= item.start_byte());
            let start = inside.map_or(end, |start| {
                errors.partition_point(|error| error.end_byte() <= start)
            });
            if start != around.start {
                self.damaged_around.clear();
                around = start..start;
            }
            for error in &errors[around.end..end] {
                let names = self.damaged_names(*error);
                self.damaged_around.extend(names);
            }
            around.end = end;
            self.scopes.close(0);
            self.generic_parameters.clear();
            self.tags.clear();
            self.enum_fields.clear();
            self.copies.clear();
            self.damaged = FxHashSet::default();
            self.broken_variables = FxHashMap::default();
            self.end = usize::MAX;
            if item.has_error() {
                self.damaged = self.damaged_names(*item);
                self.broken_variables = broken_variables(*item, self.source);
                self.damaged.extend(self.broken_variables.keys());
                self.end = lost_function(*item, self.source).unwrap_or(usize::MAX);
            }
            self.item(*item);
            self.link_pending_fields();
            self.namespace = namespace;
        }
    }

    fn damaged_names(&self, around: Node<'a>) -> FxHashSet<&'a str> {
        let mut end = 0;
        let names = around.descendants().filter(|node| {
            if node.is_error() {
                end = end.max(node.end_byte());
            }
            node.start_byte() < end && is_name(*node, self.source)
        });
        names.map(|name| self.text(name)).collect()
    }

    fn define_items(&mut self, items: impl Iterator<Item = Node<'a>>, info: &FileInfo) {
        let mut declared = info.declared.iter();
        for item in items {
            let kind = match item.kind() {
                "struct_declaration" => SymbolKind::Struct,
                "enum_declaration" => SymbolKind::Enum,
                "type_alias_declaration" => SymbolKind::TypeAlias,
                "variable_declaration" => {
                    let is_variable = item.children().any(|child| child.kind() == "var");
                    if is_variable {
                        SymbolKind::Variable
                    } else {
                        SymbolKind::Constant
                    }
                }
                _ => SymbolKind::Function,
            };
            let is_type = matches!(kind, SymbolKind::Struct | SymbolKind::Enum);
            for (position, name) in declared_names(item).into_iter().enumerate() {
                let Some(declared) = declared.next() else {
                    return;
                };
                let kind = match name.parent().map(|parent| parent.kind()) {
                    Some("enum_variant") => SymbolKind::EnumMember,
                    _ if is_type && position > 0 => SymbolKind::Field,
                    _ => kind,
                };
                if kind == SymbolKind::Function
                    && item.child_by_field_name("type_parameters").is_some()
                {
                    self.functions.insert(item.start_byte(), declared.key);
                }
                let name = split_name(name).1;
                self.said.insert(name.start_byte());
                let definition = Definition {
                    of_type: declared.ty,
                    ..Definition::new(self.text(name), kind)
                };
                self.out.define(name.byte_range(), declared.key, definition);
            }
        }
    }

    fn item(&mut self, item: Node<'a>) {
        let name = item.child_by_field_name("name");
        if let Some(name) = name.filter(|name| name.kind() == "scoped_identifier") {
            self.namespace = name
                .child_by_field_name("namespace")
                .map_or("", |namespace| {
                    self.said.insert(namespace.start_byte());
                    self.link_namespace(namespace);
                    self.text(namespace)
                });
        }
        match item.kind() {
            "struct_declaration" | "enum_declaration" => {
                self.type_parameters(item, false);
                for field in item
                    .descendants()
                    .filter(|node| node.kind() == "field_declaration")
                {
                    let ty = field.child_by_field_name("type");
                    ty.into_iter().for_each(|ty| _ = self.ty(ty));
                    let default = field.child_by_field_name("default");
                    default.into_iter().for_each(|value| _ = self.value(value));
                }
            }
            "type_alias_declaration" => {
                let ty = item.child_by_field_name("type");
                ty.into_iter().for_each(|ty| _ = self.ty(ty));
            }
            "function_declaration" | "extern_member" => {
                let head = self.head(item);
                self.function(item, &head);
            }
            "variable_declaration" => {
                let ty = item.child_by_field_name("type");
                ty.into_iter().for_each(|ty| _ = self.ty(ty));
                all(item, "value").for_each(|value| _ = self.value(value));
                self.skip_words(item);
            }
            _ => {}
        }
    }

    // --- Names ---

    /// The parser treats `reduce` and `par` modifiers as identifiers, not keywords.
    fn skip_words(&mut self, node: Node<'a>) {
        let words = node
            .children()
            .filter(|child| child.kind() == "identifier" && child.field_name().is_none());
        self.said.extend(words.map(|word| word.start_byte()));
    }

    /// Leave references that may cross a damaged boundary open, even for implicit locals.
    fn reference_range(&mut self, name: Node<'a>) -> Option<std::ops::Range<usize>> {
        let start = name.start_byte();
        self.said.insert(start);
        if start >= self.end || self.at_gaps.contains_key(&start) {
            self.out.open(name.byte_range());
            return None;
        }
        Some(name.byte_range())
    }

    fn say(&mut self, name: Node<'a>, target: Option<Target>) {
        let Some(at) = self.reference_range(name) else {
            return;
        };
        match target {
            Some(target) => self.out.refer(at, target),
            None => self.out.outside(at),
        }
    }

    fn link(&mut self, name: Node<'a>, key: Key, is_outside: bool) {
        self.say(name, (!is_outside).then_some(Target::Symbol(key)));
    }

    fn open(&mut self, name: Node<'a>) {
        self.said.insert(name.start_byte());
        self.out.open(name.byte_range());
    }

    /// An invisible project declaration can still be relevant: the compiler skips unused
    /// generics, and a function may use types from its caller's namespace.
    fn nothing(&mut self, name: Node<'a>, spaces: &[Space], within: Within) {
        let is_declared = |space: &Space| {
            let question = Question::Declared {
                file: self.file,
                space: *space,
                namespace: within.own.filter(|_| !within.is_global),
                name: Name::of(self.text(name)),
            };
            self.view.ask(question).is_some()
        };
        if self.is_damaged || spaces.iter().any(is_declared) {
            self.open(name)
        } else {
            self.say(name, None)
        }
    }

    fn refer_local(&mut self, name: Node<'a>, local: &Local) {
        match local.kind {
            Kind::Implicit => {
                if let Some(at) = self.reference_range(name) {
                    self.out.implicit_block_parameter(at);
                }
            }
            Kind::Unclear => self.open(name),
            _ => self.say(name, Some(Target::Local(local.number))),
        }
    }

    /// Ambiguity matters only if at least one target could be local to the project.
    fn open_unless(&mut self, name: Node<'a>, is_outside: bool) {
        if is_outside {
            self.say(name, None)
        } else {
            self.open(name)
        }
    }

    fn define_local(&mut self, name: Node<'a>, kind: SymbolKind, ty: &Type) -> u32 {
        let number = self.locals.len() as u32;
        self.locals.push(name.start_byte());
        self.said.insert(name.start_byte());
        let definition = Definition {
            of_type: ty.declared(),
            ..Definition::new(self.text(name), kind)
        };
        self.out
            .define(name.byte_range(), Target::Local(number), definition);
        number
    }

    fn variable(&mut self, name: Node<'a>, ty: Type) {
        self.add_local(name, SymbolKind::Variable, Kind::Variable, ty);
    }

    fn add_local(&mut self, name: Node<'a>, symbol: SymbolKind, kind: Kind, ty: Type) {
        if self.at_gaps.get(&name.start_byte()) == Some(&true) {
            self.open(name);
            self.add_unclear(self.text(name));
            return;
        }
        let number = self.define_local(name, symbol, &ty);
        self.scopes.add(self.text(name), Local { number, kind, ty });
    }

    /// Shadows previous bindings without selecting a target.
    fn add_unclear(&mut self, name: &'a str) {
        let (number, kind, ty) = (0, Kind::Unclear, Type::Unknown);
        self.scopes.add(name, Local { number, kind, ty });
    }

    fn namespace_name(&mut self, name: Node<'a>) {
        self.said.insert(name.start_byte());
        self.link_namespace(name);
    }

    fn link_namespace(&mut self, name: Node<'a>) {
        let question = Question::Namespace {
            file: self.file,
            name: Name::of(self.text(name)),
        };
        match self.view.ask(question) {
            Some(Answer::Namespace(info)) => self.link(name, info.key, info.is_outside),
            Some(_) => self.open(name),
            None => self.nothing(name, &[Space::Namespaces], Within::from("")),
        }
    }

    /// Links the namespace prefix and returns the unqualified name and lookup context.
    fn within(&mut self, node: Node<'a>) -> (Node<'a>, Within, bool) {
        let (namespace, name) = split_name(node);
        let within = match namespace {
            None => Within::from(self.namespace),
            Some(None) => Within::only(""),
            Some(Some(namespace)) => {
                let text = self.text(namespace);
                match self.aliases.get(text).copied() {
                    Some((target, number)) => {
                        self.say(namespace, Some(Target::Local(number)));
                        Within::only(target)
                    }
                    None => {
                        self.namespace_name(namespace);
                        Within::only(text)
                    }
                }
            }
        };
        (name, within, namespace.is_none())
    }

    fn expression_local(&self, name: Node<'a>) -> Option<&Local> {
        self.scopes.expression(
            self.text(name),
            name.start_byte(),
            self.level,
            self.view.budget(),
        )
    }

    /// Rejects locals that a damaged declaration between definition and use could shadow.
    fn local(&self, name: Node<'a>) -> Option<Local> {
        let text = self.text(name);
        let local = self.expression_local(name)?;
        let start = self.locals.get(local.number as usize).copied().unwrap_or(0);
        (!self.is_broken_between(text, start, name)).then(|| local.clone())
    }

    fn is_broken_between(&self, text: &str, start: usize, name: Node<'a>) -> bool {
        let starts = self
            .broken_variables
            .get(text)
            .map_or(&[][..], Vec::as_slice);
        let next = starts.get(starts.partition_point(|other| *other <= start));
        next.is_some_and(|next| *next < name.start_byte())
    }

    fn is_hidden(&self, name: &str) -> bool {
        let is_around = self.around.as_ref().is_some_and(|scopes| scopes.has(name));
        is_around || self.damaged.contains(name) || self.damaged_around.contains(name)
    }

    /// A missing file alone is not evidence of a global variable.
    fn ask_variable(&self, name: &str, within: Within) -> Option<Answer<'v>> {
        let answer = self.view.ask(Question::Variable {
            file: self.file,
            within,
            name: Name::of(name),
        });
        answer.filter(|answer| !matches!(answer, Answer::Missing))
    }

    // --- Types ---

    fn all_types(&mut self, types: impl Iterator<Item = Node<'a>>) -> Vec<Type> {
        types.map(|ty| self.ty(ty)).collect()
    }

    fn ty(&mut self, node: Node<'a>) -> Type {
        let budget = self.view.budget();
        budget
            .deeper(|| self.read_type(node))
            .unwrap_or(Type::Unknown)
    }

    fn read_type(&mut self, node: Node<'a>) -> Type {
        let field = |field: &str| node.child_by_field_name(field);
        match node.kind() {
            "primitive_type" => scalar(self.text(node)).map_or(Type::Unknown, Type::Scalar),
            "named_type" => {
                let arguments = self.all_types(entries(node, "arguments"));
                field("name").map_or(Type::Unknown, |name| self.type_name(name, &arguments))
            }
            "function_type" => {
                self.all_types(node.named_children());
                Type::Function
            }
            "index_type" => {
                field("domain")
                    .into_iter()
                    .for_each(|domain| self.storage(domain));
                Type::Number
            }
            "const_type" | "linear_type" | "parenthesized_type" => {
                let inner = node.named_children().next();
                inner.map_or(Type::Unknown, |inner| self.ty(inner))
            }
            "array_type" | "slice_type" => {
                let element = field("element").map_or(Type::Unknown, |element| self.ty(element));
                for size in [field("size"), field("capacity")].into_iter().flatten() {
                    self.value(size);
                }
                Type::list(list_kind(node), element)
            }
            "reference_type" => {
                field("pool")
                    .into_iter()
                    .for_each(|pool| self.storage(pool));
                field("target").map_or(Type::Unknown, |target| self.ty(target).reference())
            }
            "optional_type" => {
                match field("target").map_or(Type::Unknown, |target| self.ty(target)) {
                    // Optional indices remain numeric, not references.
                    Type::Number => Type::Number,
                    target => target.optional(),
                }
            }
            "variable_mode_type" => {
                match field("target").map_or(Type::Unknown, |target| self.ty(target)) {
                    Type::Named(mut named) => {
                        named.is_variable = true;
                        Type::Named(named)
                    }
                    target => target,
                }
            }
            "variant_type" => {
                let of = field("target").map_or(Type::Unknown, |target| self.ty(target));
                field("variant").map_or(Type::Unknown, |name| self.variant(&of, name))
            }
            _ => Type::Unknown,
        }
    }

    fn type_name(&mut self, node: Node<'a>, arguments: &[Type]) -> Type {
        self.type_and_arity(node, arguments).0
    }

    fn type_and_arity(&mut self, node: Node<'a>, arguments: &[Type]) -> (Type, usize) {
        let (name, within, is_alone) = self.within(node);
        let text = self.text(name);
        if is_alone {
            if let Some(local) = self.scopes.type_parameter(text) {
                let (number, ty) = (local.number, local.ty.clone());
                self.say(name, Some(Target::Local(number)));
                return (ty, 0);
            }
            if self.is_hidden(text) {
                self.open(name);
                return (Type::Unknown, 0);
            }
        }
        let question = Question::Type {
            file: self.file,
            within,
            name: Name::of(text),
        };
        match self.view.ask(question) {
            Some(Answer::Type(info)) => {
                self.link(name, info.key, info.is_outside);
                (info.ty.with(arguments), info.parameters as usize)
            }
            Some(_) => {
                self.open(name);
                (Type::Unknown, 0)
            }
            None => {
                self.nothing(name, &[Space::Types], within);
                (Type::Unknown, 0)
            }
        }
    }

    /// An unknown enum requires a unique variant name across visible declarations.
    fn variant(&mut self, of: &Type, name: Node<'a>) -> Type {
        let text = self.text(name);
        // `const for <N, V> in variants<Shape>` declares names for variants.
        if let Some(local) = self
            .expression_local(name)
            .filter(|local| matches!(local.kind, Kind::Variant(_)))
        {
            let number = local.number;
            self.say(name, Some(Target::Local(number)));
            return Type::Unknown;
        }
        match of.target() {
            Type::Named(named) if named.is_enum => {
                let question = Question::Member {
                    of: named.key,
                    name: Name::of(text),
                };
                if let Some(Answer::Member(member)) = self.view.ask(question) {
                    self.link(name, member.key, member.is_outside);
                    // Only a resolved constructor directly assigned to the field is evidence.
                    if let Some(value) = name.parent().filter(|n| n.field_name() == Some("right"))
                        && let Some(write) = value
                            .parent()
                            .filter(|n| n.kind() == "assignment_statement")
                        && write
                            .child_by_field_name("operator")
                            .is_some_and(|op| op.kind() == "=")
                    {
                        let mut left = all(write, "left");
                        if let (Some(field), None) = (left.next(), left.next()) {
                            self.constrain(field, of);
                        }
                    }
                    return Type::variant(named.clone(), member.key);
                }
                self.open(name);
            }
            Type::Unknown | Type::Parameter(_) | Type::Element(_) => {
                let question = Question::AnyMember {
                    file: self.file,
                    is_variant: true,
                    name: Name::of(text),
                };
                match self.view.ask(question) {
                    Some(Answer::Member(member)) => self.link(name, member.key, member.is_outside),
                    Some(_) => self.open(name),
                    None => self.nothing(name, &[Space::Variants], Within::from("")),
                }
            }
            _ => self.open(name),
        }
        Type::Unknown
    }

    /// Resolve the variable or field path that owns an index.
    fn storage(&mut self, node: Node<'a>) {
        let mut parts = node.named_children();
        let Some(first) = parts.next() else {
            return;
        };
        let mut ty = self.name(first);
        for field in parts {
            ty = self.member(&ty, field);
        }
    }

    // --- Declarations inside of functions ---

    /// Preserve generic placeholders in signatures; the body has no concrete bindings.
    fn type_parameters(&mut self, node: Node<'a>, is_head: bool) -> Vec<(&'a str, Local)> {
        let mut parameters = Vec::new();
        for parameter in entries(node, "type_parameters") {
            let Some(name) = parameter.child_by_field_name("name") else {
                continue;
            };
            let number = parameters.len() as u32;
            let ty = if is_head {
                Type::Parameter(number)
            } else {
                Type::Unknown
            };
            let local = Local {
                number: self.define_local(name, SymbolKind::TypeParameter, &Type::Unknown),
                kind: Kind::TypeParameter(number),
                ty,
            };
            self.scopes.add(self.text(name), local.clone());
            parameters.push((self.text(name), local));
        }
        parameters
    }

    fn head(&mut self, node: Node<'a>) -> Head<'a> {
        let start = self.scopes.open();
        let type_parameters = self.type_parameters(node, true);
        let bounds = entries(node, "type_parameters");
        let bounds = bounds.filter(|parameter| parameter.child_by_field_name("name").is_some());
        let mut signature = Signature::default();
        for parameter in bounds {
            let bound = parameter.child_by_field_name("bound");
            bound.into_iter().for_each(|bound| _ = self.ty(bound));
            signature.type_parameters.push(TypeParameter {
                is_integer: parameter.kind() == "integer_parameter",
                receives: None,
            });
        }
        let mut parameters = Vec::new();
        for parameter in entries(node, "parameters").filter(|child| child.kind() == "parameter") {
            let ty = parameter.child_by_field_name("type").map(|ty| self.ty(ty));
            if let Some(name) = parameter.child_by_field_name("name") {
                if matches!(
                    ty.as_ref().map(Type::target),
                    None | Some(Type::Parameter(_))
                ) {
                    let position = ty
                        .as_ref()
                        .map(|_| Argument::Value(signature.parameters.len() as u32));
                    let generic = Generic {
                        position,
                        is_reference: matches!(ty, Some(Type::Reference(_))),
                    };
                    self.generic_parameters.insert(name.start_byte(), generic);
                }
                let inside = ty.as_ref().map_or(Type::Unknown, |ty| ty.with(&[]));
                parameters.push((name, inside));
            }
            signature.parameters.push(Parameter {
                ty,
                unresolved_spelling: None,
                has_default: parameter.child_by_field_name("default").is_some(),
            });
        }
        let modifiers = node
            .children()
            .filter(|child| child.kind() == "function_modifier");
        let is_coroutine = modifiers
            .into_iter()
            .any(|modifier| self.text(modifier) == "coro");
        let results = self.all_types(all(node, "result"));
        if !is_coroutine {
            signature.results = results;
        }
        for ty in [
            node.child_by_field_name("yields"),
            node.child_by_field_name("resumes"),
        ] {
            ty.into_iter().for_each(|ty| _ = self.ty(ty));
        }
        self.scopes.close(start);
        Head {
            signature: Rc::new(signature),
            type_parameters,
            parameters,
        }
    }

    fn function(&mut self, node: Node<'a>, head: &Head<'a>) {
        let add_type_parameters = |scopes: &mut Scopes<'a>| {
            for (name, local) in &head.type_parameters {
                let ty = Type::Unknown;
                scopes.add(
                    name,
                    Local {
                        ty,
                        ..local.clone()
                    },
                );
            }
        };
        let defaults = entries(node, "parameters")
            .filter_map(|parameter| parameter.child_by_field_name("default"));
        let defaults = defaults.collect::<Vec<_>>();
        if !defaults.is_empty() {
            // Default expressions cannot capture locals.
            let mut own = Scopes::default();
            add_type_parameters(&mut own);
            let mut around = std::mem::replace(&mut self.scopes, own);
            let start = around.open();
            for (name, _) in &head.parameters {
                let (number, kind, ty) = (0, Kind::Unclear, Type::Unknown);
                around.add(self.text(*name), Local { number, kind, ty });
            }
            let before = self.around.replace(around);
            defaults.into_iter().for_each(|value| _ = self.value(value));
            if let Some(around) = std::mem::replace(&mut self.around, before) {
                self.scopes = around;
                self.scopes.close(start);
            }
        }
        let start = self.scopes.open();
        add_type_parameters(&mut self.scopes);
        for (name, ty) in &head.parameters {
            self.add_local(*name, SymbolKind::Parameter, Kind::Variable, ty.clone());
        }
        self.level += 1;
        let outer = self.specialization.take();
        let requires = node.child_by_field_name("requires");
        requires
            .into_iter()
            .for_each(|requires| _ = self.value(requires));
        if !node.has_error() {
            let independent = self.level == 1
                || !head.type_parameters.is_empty()
                || head.signature.parameters.iter().any(|p| p.ty.is_none());
            self.specialization = if independent {
                Some(node.start_byte())
            } else {
                outer
            };
        }
        let body = node.child_by_field_name("body");
        body.into_iter().for_each(|body| _ = self.block(body));
        self.specialization = outer;
        self.level -= 1;
        self.scopes.close(start);
    }

    /// The last value determines the block type.
    fn block(&mut self, node: Node<'a>) -> Type {
        let start = self.scopes.open();
        let ty = self.statements(node);
        self.scopes.close(start);
        ty
    }

    fn statements(&mut self, node: Node<'a>) -> Type {
        let outer = self.body.replace(node);
        self.blocks += 1;
        let block = self.blocks;
        let mut heads = Vec::new();
        let end = self.end;
        let is_known = |statement: &Node<'_>| statement.start_byte() < end;
        let functions = node
            .children()
            .filter(|child| child.kind() == "function_declaration");
        for statement in functions.filter(is_known) {
            let Some(name) = statement.child_by_field_name("name") else {
                continue;
            };
            if !self.view.budget().spend(1) {
                break;
            }
            let number =
                self.define_local(split_name(name).1, SymbolKind::Function, &Type::Unknown);
            let head = self.head(statement);
            let nested = Nested {
                number,
                signature: Rc::clone(&head.signature),
                start: statement.start_byte(),
                block,
                level: self.level,
            };
            self.scopes
                .add_function(self.text(split_name(name).1), nested);
            heads.push(head);
        }
        let mut heads = heads.iter();
        let mut last = Type::Unknown;
        for statement in node.named_children().filter(is_known) {
            if statement.field_name().is_some() {
                continue;
            }
            last = match statement.kind() {
                "function_declaration" => {
                    if statement.child_by_field_name("name").is_some()
                        && let Some(head) = heads.next()
                    {
                        self.function(statement, head);
                    }
                    Type::Unknown
                }
                _ => self.value(statement),
            };
        }
        self.body = outer;
        last
    }

    fn declaration(&mut self, node: Node<'a>) {
        let written = node.child_by_field_name("type").map(|ty| self.ty(ty));
        let names = all(node, "name").collect::<Vec<_>>();
        let nodes = all(node, "value").collect::<Vec<_>>();
        let gap = first_gap(node);
        // Paired initializers see earlier bindings, but not their own. A shared
        // multi-result call must run before any of its names enter scope.
        let paired = gap.is_none() && nodes.len() == names.len();
        let mut types = match *nodes {
            _ if paired => Vec::new(),
            [value] if names.len() > 1 => self.results(value),
            _ => nodes.iter().map(|value| self.value(*value)).collect(),
        };
        if gap.is_some() {
            types.clear();
        }
        let mut types = types.into_iter();
        let is_constant = node.children().all(|child| child.kind() != "var");
        for (position, name) in names.into_iter().enumerate() {
            let ty = if paired {
                self.value(nodes[position])
            } else {
                types.next().unwrap_or(Type::Unknown)
            };
            // Recovery can drop `a ==` from `let a == b` or accept an invalid `let a::b`.
            if name.kind() != "identifier" || gap.is_some_and(|gap| gap < name.start_byte()) {
                let source = self.source;
                let names = name.descendants().filter(|part| is_name(*part, source));
                for name in names.map(|name| text(name, source)) {
                    self.damaged.insert(name);
                    self.add_unclear(name);
                }
                continue;
            }
            let mut tag = None;
            let ty = match (&written, ty) {
                (Some(declared @ Type::Named(of)), value) if of.is_enum && !of.is_variable => {
                    tag = self
                        .body
                        .filter(|block| !block.has_error())
                        .map(|block| Tag {
                            block,
                            key: tag_of(declared, &value),
                            pending: None,
                        });
                    declared.clone()
                }
                (Some(ty), _) => ty.clone(),
                // Constants retain their contextual literal type.
                (None, Type::Float) if is_constant => Type::Float,
                // `var list = [];`
                (None, Type::List(list)) if *list.element == Type::Unknown && !is_constant => {
                    Type::list(ListKind::Growing, Type::Unknown)
                }
                (None, ty) => ty.stored(),
            };
            // Resolve the initializer before a same-named declaration shadows it.
            let mut copy = None;
            if paired && written.is_none() && ty == Type::Unknown {
                let value = nodes[position];
                copy = self.receiver(value);
                if value.kind() == "struct_literal"
                    && value.child_by_field_name("variant").is_none()
                    && value.child_by_field_name("type_arguments").is_none()
                    && let Some(target) = value.child_by_field_name("name")
                    && target.kind() == "identifier"
                    && let Some(parameter) = self.scopes.type_parameter(self.text(target))
                    && let Kind::TypeParameter(index) = parameter.kind
                {
                    let generic = Generic {
                        position: Some(Argument::Type(index)),
                        is_reference: false,
                    };
                    self.generic_parameters.insert(name.start_byte(), generic);
                }
            }
            self.variable(name, ty);
            if let Some((_, source)) = copy
                && let Some(local) = self.local(name)
            {
                self.copies.insert(local.number, source);
            }
            if let Some(tag) = tag
                && let Some(local) = self.local(name)
            {
                self.tags.insert(local.number, tag);
            }
        }
        self.skip_words(node);
    }

    /// A write in a conditional, loop or nested function is not a straight-line write.
    fn assignment(&mut self, node: Node<'a>) {
        let mut target = None;
        for (position, left) in all(node, "left").enumerate() {
            self.value(left);
            target = (position == 0 && left.kind() == "identifier").then_some(left);
        }
        let value = self.field(node, "right");
        let operator = node.child_by_field_name("operator");
        if let Some(name) = target
            && operator.is_some_and(|op| op.kind() == "=")
            && let Some(local) = self.local(name)
            && let Some(tag) = self.tags.get_mut(&local.number)
            && node.parent() == Some(tag.block)
            && tag.pending == Some(name.start_byte())
        {
            tag.pending = None;
            tag.key = tag_of(&local.ty, &value);
        }
    }

    /// Bind the written names in `const for <N, A> in fields<T>` once. Uses of
    /// `A` refer to that binding, not to a generated copy of each field.
    fn compile_time_loop(&mut self, node: Node<'a>) {
        let Some(source) = node.child_by_field_name("source") else {
            return;
        };
        let kind = source.children().next().map_or("", |first| first.kind());
        let mut ty = Type::Unknown;
        for part in source.named_children() {
            match kind {
                "[" => ty = self.value(part),
                _ => _ = self.ty(part),
            }
        }
        for (position, name) in all(node, "name").enumerate() {
            let (symbol, kind, ty) = match (kind, position) {
                ("fields" | "variants", 0) => (
                    SymbolKind::Constant,
                    Kind::Constant(self.blocks),
                    Type::bytes(ListKind::Slice),
                ),
                ("fields", 1) => (
                    SymbolKind::Constant,
                    Kind::Field(self.blocks),
                    Type::Unknown,
                ),
                ("variants", 1) => (
                    SymbolKind::Constant,
                    Kind::Variant(self.blocks),
                    Type::Unknown,
                ),
                ("[", _) => (
                    SymbolKind::Constant,
                    Kind::Constant(self.blocks),
                    ty.clone(),
                ),
                _ => (
                    SymbolKind::TypeParameter,
                    Kind::ExpandedType(self.blocks),
                    Type::Unknown,
                ),
            };
            self.add_local(name, symbol, kind, ty);
        }
    }

    // --- Values ---

    fn value(&mut self, node: Node<'a>) -> Type {
        let budget = self.view.budget();
        let outer = self.specialization;
        if node.kind().starts_with("const_") {
            self.specialization = None;
        }
        let ty = budget
            .deeper(|| self.read_value(node))
            .unwrap_or(Type::Unknown);
        self.specialization = outer;
        if has_gap(node) { Type::Unknown } else { ty }
    }

    fn field(&mut self, node: Node<'a>, field: &str) -> Type {
        let value = node.child_by_field_name(field);
        value.map_or(Type::Unknown, |value| self.value(value))
    }

    fn read_value(&mut self, node: Node<'a>) -> Type {
        if node.start_byte() >= self.end || is_misread(node, self.view.budget()) {
            self.tags.clear();
            return Type::Unknown;
        }
        match node.kind() {
            "identifier" | "scoped_identifier" => self.name(node),
            "int_literal" | "char_literal" => Type::Integer,
            "float_literal" => Type::Float,
            "boolean_literal" => Type::BOOL,
            "string_literal" | "raw_string_literal" => Type::bytes(ListKind::Slice),
            "null" => Type::Null,
            "binary_expression" => self.binary(node),
            "unary_expression" => {
                let operand = self.field(node, "operand");
                match node
                    .child_by_field_name("operator")
                    .map(|operator| operator.kind())
                {
                    Some("!") => Type::BOOL,
                    Some("&") => operand.reference(),
                    _ => operand,
                }
            }
            "cast_expression" => {
                self.field(node, "value");
                let ty = node.child_by_field_name("type");
                ty.map_or(Type::Unknown, |ty| self.ty(ty))
            }
            "call_expression" => self
                .results(node)
                .into_iter()
                .next()
                .unwrap_or(Type::Unknown),
            "field_expression" => self.field_access(node),
            "index_expression" => {
                let list = self.field(node, "value");
                self.field(node, "index");
                list.element()
            }
            "slice_expression" => {
                let list = self.field(node, "value");
                for bound in [
                    node.child_by_field_name("start"),
                    node.child_by_field_name("end"),
                ] {
                    let bound = bound.and_then(|bound| bound.named_children().next());
                    bound.into_iter().for_each(|bound| _ = self.value(bound));
                }
                match list.element() {
                    Type::Unknown => Type::Unknown,
                    element => Type::list(ListKind::Slice, element),
                }
            }
            "array_literal" => self.array(node),
            "struct_literal" => self.structure(node),
            "variant_constant" => {
                let types = self.all_types(entries(node, "type_arguments"));
                let name = node.child_by_field_name("name");
                let of = name.map_or(Type::Unknown, |name| self.type_name(name, &types));
                let variant = node.child_by_field_name("variant");
                variant
                    .into_iter()
                    .for_each(|variant| _ = self.variant(&of, variant));
                of
            }
            "if_expression" => self.condition(node),
            "match_expression" => self.selection(node),
            "for_expression" => {
                self.repetition(node);
                Type::Unknown
            }
            "block" => self.block(node),
            "block_expression" | "loop_expression" => {
                let body = node.child_by_field_name("body");
                let ty = body.map_or(Type::Unknown, |body| self.block(body));
                // A loop can yield a value through `break` rather than its final expression.
                if node.kind() == "loop_expression" {
                    Type::Unknown
                } else {
                    ty
                }
            }
            "variable_declaration" => {
                self.declaration(node);
                Type::Unknown
            }
            "assignment_statement" => {
                self.assignment(node);
                Type::Unknown
            }
            "const_for_statement" => {
                let start = self.scopes.open();
                self.compile_time_loop(node);
                self.field(node, "body");
                self.scopes.close(start);
                Type::Unknown
            }
            "const_query" => {
                let name = node.child_by_field_name("name");
                name.into_iter().for_each(|name| self.say(name, None));
                self.all_types(
                    node.named_children()
                        .filter(|child| child.field_name().is_none()),
                );
                Type::BOOL
            }
            "return_expression" => {
                for child in node.named_children() {
                    match child.field_name() {
                        Some("target") => _ = self.name(child),
                        _ if child.kind() == "from" => {}
                        _ => _ = self.value(child),
                    }
                }
                Type::Unknown
            }
            "ERROR" => Type::Unknown,
            kind => {
                let body = self.body;
                if matches!(kind, "while_expression" | "defer_statement") {
                    self.body = None;
                }
                let mut last = Type::Unknown;
                for child in node.named_children() {
                    last = self.value(child);
                }
                self.body = body;
                if kind == "parenthesized_expression" {
                    last
                } else {
                    Type::Unknown
                }
            }
        }
    }

    /// Walks the left spine of a binary expression without recursion per operator.
    fn binary(&mut self, node: Node<'a>) -> Type {
        let mut operations = Vec::new();
        let mut first = node;
        while first.kind() == "binary_expression" && self.view.budget().spend(1) {
            operations.push(first);
            let Some(left) = first.child_by_field_name("left") else {
                break;
            };
            first = left;
        }
        let mut ty = match first.kind() {
            "binary_expression" => Type::Unknown,
            _ => self.value(first),
        };
        for operation in operations.into_iter().rev() {
            let right = self.field(operation, "right");
            let operator = operation.child_by_field_name("operator");
            ty = match operator.map_or("", |operator| operator.kind()) {
                "+" | "-" | "*" | "/" | "%" | "&" | "|" | "^" => ty.computed_with(&right),
                "<<" | ">>" => ty.target().clone(),
                _ => Type::BOOL,
            };
        }
        ty
    }

    fn array(&mut self, node: Node<'a>) -> Type {
        let count = node.child_by_field_name("count");
        let capacity = node.child_by_field_name("capacity");
        let mut element = None;
        for value in node.named_children() {
            let ty = self.value(value);
            if Some(value) != count && Some(value) != capacity {
                element = Some(match element {
                    Some(before) => ty.or(before),
                    None => ty,
                });
            }
        }
        let kind = if capacity.is_some() {
            ListKind::Limited
        } else {
            ListKind::Fixed
        };
        let element = element.filter(|element| !matches!(element, Type::Reference(_)));
        Type::list(kind, element.unwrap_or(Type::Unknown))
    }

    fn structure(&mut self, node: Node<'a>) -> Type {
        let types = self.all_types(entries(node, "type_arguments"));
        let name = node.child_by_field_name("name");
        let (mut ty, arity) =
            name.map_or((Type::Unknown, 0), |name| self.type_and_arity(name, &types));
        if let Some(variant) = node.child_by_field_name("variant") {
            ty = self.variant(&ty, variant);
        }
        let Some(body) = node.child_by_field_name("body") else {
            return ty;
        };
        // Infer only parameters of the written name. An alias already fixes its target's arguments.
        let mut found = if types.is_empty() && ty != Type::Unknown {
            vec![Type::Unknown; arity]
        } else {
            Vec::new()
        };
        self.initializers(body, &ty, &mut found);
        if found.is_empty() {
            return ty;
        }
        match ty {
            Type::Named(mut named) => {
                named.arguments = found.into();
                Type::named(named)
            }
            Type::Variant(mut variant) => {
                variant.of.arguments = found.into();
                Type::variant(variant.of, variant.key)
            }
            other => other,
        }
    }

    fn initializers(&mut self, list: Node<'a>, of: &Type, found: &mut [Type]) {
        for part in list.named_children() {
            match part.kind() {
                "field_initializer" => {
                    let field = part.child_by_field_name("name");
                    let value = self.field(part, "value");
                    if let Some((expected, Some(generic))) =
                        field.map(|field| self.member_types(of, field))
                    {
                        generic.bind(&value, found);
                        // A plain struct field fixes the type of a directly copied path.
                        // Neither a conversion nor an inferred type argument proves it.
                        if value == Type::Unknown
                            && let Type::Named(named) = &expected
                            && !named.is_enum
                            && !named.is_variable
                            && named.arguments.is_empty()
                            && let Some(path) = part.child_by_field_name("value")
                            && path.kind() == "field_expression"
                        {
                            self.constrain(path, &expected);
                        }
                    }
                }
                "const_for_initializer" => {
                    let start = self.scopes.open();
                    self.compile_time_loop(part);
                    for body in all(part, "body") {
                        self.nested_initializers(body, of, found);
                    }
                    self.scopes.close(start);
                }
                "const_if_initializer" => {
                    for child in part.named_children() {
                        match child.kind() {
                            "initializer_list" => self.nested_initializers(child, of, found),
                            _ => _ = self.value(child),
                        }
                    }
                }
                _ => _ = self.value(part),
            }
        }
    }

    fn nested_initializers(&mut self, list: Node<'a>, of: &Type, found: &mut [Type]) {
        let budget = self.view.budget();
        let outer = self.specialization.take();
        budget.deeper(|| self.initializers(list, of, found));
        self.specialization = outer;
    }

    fn condition(&mut self, node: Node<'a>) -> Type {
        let mut ty = None;
        let mut next = Some(node);
        // Avoid recursive descent through long `else if` chains.
        while let Some(node) = next.take()
            && self.view.budget().spend(1)
        {
            if is_misread(node, self.view.budget()) {
                return Type::Unknown;
            }
            self.field(node, "condition");
            let mut branches = vec![node.child_by_field_name("consequence")];
            match node.child_by_field_name("alternative") {
                Some(other) if other.kind() == "if_expression" => next = Some(other),
                other => branches.push(other),
            }
            for branch in branches.into_iter().flatten() {
                let branch = self.block(branch);
                ty = Some(match ty {
                    Some(before) => branch.or(before),
                    None => branch,
                });
            }
        }
        ty.unwrap_or(Type::Unknown)
    }

    /// An unresolved `x.field` can still have a fixed type in a generic function.
    /// Do not share evidence between specializations, closures or shadowing locals.
    fn local_field(&self, node: Node<'a>) -> Option<(usize, u32, &'a str)> {
        if node.kind() != "field_expression" {
            return None;
        }
        let receiver = node.child_by_field_name("value")?;
        let field = node.child_by_field_name("field")?;
        if receiver.kind() != "identifier"
            || self
                .expression_local(field)
                .is_some_and(|local| matches!(local.kind, Kind::Field(_)))
        {
            return None;
        }
        let local = self.local(receiver)?;
        if local.kind != Kind::Variable || local.ty != Type::Unknown {
            return None;
        }
        let mut parent = node.parent()?;
        while self.view.budget().spend(1) {
            match parent.kind() {
                "function_declaration" | "function_value" => {
                    return (!parent.has_error())
                        .then(|| (parent.start_byte(), local.number, self.text(field)));
                }
                kind if kind.starts_with("const_") => return None,
                _ => parent = parent.parent()?,
            }
        }
        None
    }

    /// Runtime branches can change the value but not its static type. Once two
    /// constraints disagree, a third cannot make the binding reliable again.
    fn constrain(&mut self, value: Node<'a>, ty: &Type) {
        let agree = |known: &mut Type| {
            if *known != *ty {
                *known = Type::Unknown;
            }
        };
        if matches!(ty, Type::Named(named) if named.is_enum && named.arguments.is_empty())
            && let Some(key) = self.local_field(value)
        {
            agree(self.enum_fields.entry(key).or_insert_with(|| ty.clone()));
        }
        let mut base = value;
        let mut path = Vec::new();
        while base.kind() == "field_expression" {
            let Some(field) = base.child_by_field_name("field") else {
                return;
            };
            if self.said.contains(&field.start_byte()) || !self.view.budget().spend(1) {
                return;
            }
            path.push(self.text(field));
            let Some(inner) = base.child_by_field_name("value") else {
                return;
            };
            base = inner;
        }
        let Some(receiver) = self.receiver(base) else {
            return;
        };
        // A reference constraint must not turn `T { .. }` into a precise owner.
        if self.constructed(receiver) {
            return;
        }
        let mut owner = self.owners.entry(receiver).or_default();
        for field in path.into_iter().rev() {
            owner = owner.fields.entry(field).or_default();
        }
        agree(owner.ty.get_or_insert_with(|| ty.clone()));
    }

    /// Observe only direct calls in the specialization declaring the callback.
    fn callback_match(&self, selection: Node<'a>, call: Node<'a>) -> Option<Matched> {
        let name = call.child_by_field_name("function")?;
        if call.kind() != "call_expression"
            || name.kind() != "identifier"
            || call.child_by_field_name("type_arguments").is_some()
            || call.child_by_field_name("trailing").is_some()
        {
            return None;
        }
        let Kind::TypeParameter(slot) = self.local(name)?.kind else {
            return None;
        };
        let Some(&function) = self
            .specialization
            .and_then(|scope| self.functions.get(&scope))
        else {
            return Some(Matched::Callback(None));
        };
        let position = Argument::Callback(slot);
        let Some(Answer::Arguments([result])) =
            self.view.ask(Question::Arguments { function, position })
        else {
            return Some(Matched::Callback(None));
        };
        let Witness::Result {
            of,
            arity,
            bare_variants,
        } = *result
        else {
            return Some(Matched::Callback(None));
        };
        let agrees = entries(call, "arguments").count() == arity as usize
            && (arity == 0 || self.complete_match(selection, of, bare_variants));
        Some(Matched::Callback(agrees.then_some(of)))
    }

    fn could_be_constant(&self, text: &str) -> bool {
        self.scopes.has(text)
            || self.is_hidden(text)
            || self
                .ask_variable(text, Within::from(self.namespace))
                .is_some()
    }

    /// Argument types are not proved at this site. Require the entire set of bare
    /// variants from the observed callback result before linking any of the arms.
    fn complete_match(&self, node: Node<'a>, of: Key, expected: u32) -> bool {
        if expected < 2 || node.has_error() {
            return false;
        }
        let mut seen = FxHashSet::default();
        for arm in node
            .named_children()
            .filter(|child| child.field_name().is_none())
        {
            if !self.view.budget().spend(1) || arm.kind() != "match_arm" {
                return false;
            }
            let Some(pattern) = arm.child_by_field_name("pattern") else {
                return false;
            };
            let mut parts = pattern.named_children();
            let (Some(part), None) = (parts.next(), parts.next()) else {
                return false;
            };
            let text = self.text(part);
            let name = Name::of(text);
            if pattern.kind() != "pattern_list"
                || part.kind() != "identifier"
                || text == "_"
                || !seen.insert(name)
                || self.could_be_constant(text)
                || !matches!(
                    self.view.ask(Question::Member { of, name }),
                    Some(Answer::Member(_))
                )
            {
                return false;
            }
        }
        seen.len() == expected as usize
    }

    fn possible_member(&mut self, owner: Option<Key>, name: Node<'a>) -> Option<Key> {
        if let Some(local) = self.expression_local(name)
            && matches!(local.kind, Kind::Variant(_) | Kind::Field(_))
        {
            self.say(name, Some(Target::Local(local.number)));
            return None;
        }
        if let Some(of) = owner
            && let Some(Answer::Member(member)) = self.view.ask(Question::Member {
                of,
                name: Name::of(self.text(name)),
            })
            && !member.is_outside
        {
            let at = self.reference_range(name)?;
            self.out.refer(at.clone(), member.key);
            self.out.open_candidate(at.start, member.key);
            return Some(member.key);
        }
        self.open(name);
        None
    }

    fn selection(&mut self, node: Node<'a>) -> Type {
        let mut value = self.field(node, "value");
        if value == Type::Unknown
            && let Some(field) = node
                .child_by_field_name("value")
                .and_then(|field| self.local_field(field))
            && let Some(ty) = self.enum_fields.get(&field)
        {
            value = ty.clone();
        }
        let value = node
            .child_by_field_name("value")
            .filter(|_| value == Type::Unknown)
            .and_then(|call| self.callback_match(node, call))
            .unwrap_or(Matched::Value(value));
        let mut ty = None;
        for arm in node
            .named_children()
            .filter(|child| child.field_name().is_none())
        {
            self.arm(arm, &value, &mut ty);
        }
        ty.unwrap_or(Type::Unknown)
    }

    fn arm(&mut self, arm: Node<'a>, value: &Matched, ty: &mut Option<Type>) {
        let start = self.scopes.open();
        match arm.kind() {
            "match_arm" => {
                let pattern = arm.child_by_field_name("pattern");
                pattern
                    .into_iter()
                    .for_each(|pattern| self.pattern(pattern, value));
                let result = self.field(arm, "value");
                *ty = Some(match ty.take() {
                    Some(before) => result.or(before),
                    None => result,
                });
            }
            "const_for_arms" | "const_if_arms" => {
                let outer = self.specialization.take();
                if arm.kind() == "const_for_arms" {
                    self.compile_time_loop(arm);
                }
                for child in arm.named_children() {
                    match (child.kind(), child.field_name()) {
                        ("match_arm" | "const_for_arms" | "const_if_arms", _) => {
                            let budget = self.view.budget();
                            budget.deeper(|| self.arm(child, value, ty));
                        }
                        (_, Some("condition")) => _ = self.value(child),
                        _ => {}
                    }
                }
                self.specialization = outer;
            }
            _ => {}
        }
        self.scopes.close(start);
    }

    fn pattern(&mut self, pattern: Node<'a>, value: &Matched) {
        if pattern.kind() == "variant_pattern" {
            let variant = pattern.child_by_field_name("variant");
            let (kind, payload) = match value {
                Matched::Value(ty) => (
                    Kind::Variable,
                    variant.map_or(Type::Unknown, |name| self.variant(ty, name)),
                ),
                Matched::Callback(of) => {
                    let key = variant.and_then(|name| self.possible_member(*of, name));
                    (Kind::Payload(key), Type::Unknown)
                }
            };
            if let Some(name) = pattern.child_by_field_name("binding") {
                self.add_local(name, SymbolKind::Variable, kind, payload);
            }
            return;
        }
        let mut pending = pattern.named_children().collect::<Vec<_>>();
        while let Some(part) = pending.pop() {
            match part.kind() {
                "range_pattern" | "negative_pattern" => pending.extend(part.named_children()),
                "scoped_identifier" => _ = self.name(part),
                "identifier" => {
                    let is_alone = part
                        .parent()
                        .is_some_and(|parent| parent.kind() == "pattern_list");
                    self.variant_or_constant(part, value, is_alone);
                }
                _ => {}
            }
        }
    }

    /// A name in a pattern is a variant if the value is an enum, and a constant if it is a number.
    fn variant_or_constant(&mut self, name: Node<'a>, matched: &Matched, can_be_variant: bool) {
        let value = match matched {
            Matched::Value(ty) => ty,
            Matched::Callback(Some(of)) if can_be_variant => {
                self.possible_member(Some(*of), name);
                return;
            }
            Matched::Callback(_) => &Type::Unknown,
        };
        match value.target() {
            Type::Named(named) if named.is_enum => _ = self.variant(value, name),
            Type::Unknown | Type::Parameter(_) | Type::Element(_) if can_be_variant => {
                let text = self.text(name);
                let variant = Question::AnyMember {
                    file: self.file,
                    is_variant: true,
                    name: Name::of(text),
                };
                let is_constant = self.could_be_constant(text);
                match (self.view.ask(variant).is_some(), is_constant) {
                    (true, false) if matches!(matched, Matched::Value(_)) => {
                        _ = self.variant(value, name)
                    }
                    (true, _) => self.open(name),
                    _ => _ = self.name(name),
                }
            }
            _ => _ = self.name(name),
        }
    }

    fn repetition(&mut self, node: Node<'a>) {
        let written = node.child_by_field_name("type").map(|ty| self.ty(ty));
        let index = node.child_by_field_name("index_type").map(|ty| self.ty(ty));
        let list = node.child_by_field_name("iterable");
        let element = match list {
            Some(range) if range.kind() == "range_expression" => {
                let (start, end) = (self.field(range, "start"), self.field(range, "end"));
                start.computed_with(&end).stored()
            }
            Some(list) => {
                let list = self.value(list);
                match list.target() {
                    // `for i in 9`
                    Type::Integer | Type::Number | Type::Scalar(_) => {
                        list.target().clone().stored()
                    }
                    _ => list.element(),
                }
            }
            None => Type::Unknown,
        };
        let element = if has_gap(node) {
            Type::Unknown
        } else {
            element
        };
        let start = self.scopes.open();
        if let Some(name) = node.child_by_field_name("name") {
            self.variable(name, written.unwrap_or(element));
        }
        if let Some(name) = node.child_by_field_name("index") {
            self.variable(name, index.unwrap_or(Type::I64));
        }
        let body = node.child_by_field_name("body");
        body.into_iter().for_each(|body| _ = self.block(body));
        self.scopes.close(start);
        self.skip_words(node);
    }

    fn name(&mut self, node: Node<'a>) -> Type {
        let (name, within, is_alone) = self.within(node);
        let text = self.text(name);
        if is_alone {
            if let Some(local) = self.local(name) {
                self.refer_local(name, &local);
                // A previous use we could not prove harmless may have exposed the storage.
                if local.kind == Kind::Variable
                    && let Some(tag) = self.tags.get_mut(&local.number)
                    && tag.pending.replace(name.start_byte()).is_some()
                {
                    self.tags.remove(&local.number);
                }
                // A type is no value, so this is a function.
                return if local.kind.is_type_parameter() {
                    Type::Function
                } else {
                    local.ty
                };
            }
            // A function value denotes the whole visible overload set until called.
            let functions = self.nested(name).into_iter();
            let numbers = functions
                .map(|function| function.number)
                .collect::<Vec<_>>();
            if !numbers.is_empty() {
                for number in numbers {
                    self.say(name, Some(Target::Local(number)));
                }
                return Type::Function;
            }
            if self.is_hidden(text) {
                self.open(name);
                return Type::Unknown;
            }
        }
        match self.ask_variable(text, within) {
            Some(Answer::Variable(info)) => {
                self.link(name, info.key, info.is_outside);
                return info.ty.clone();
            }
            Some(_) => {
                self.open(name);
                return Type::Unknown;
            }
            None => {}
        }
        let question = Question::Functions {
            file: self.file,
            within,
            name: Name::of(text),
        };
        match self.view.ask(question) {
            Some(Answer::Functions(functions)) => {
                let all = &functions.all;
                if functions.has_more || !self.view.budget().spend(all.len()) {
                    self.open(name);
                } else if all
                    .iter()
                    .all(|one| one.is_everywhere && !one.function.is_outside)
                {
                    for one in all {
                        self.say(name, Some(Target::Symbol(one.function.key)));
                    }
                } else {
                    // An outside marker would disappear beside a project target.
                    self.open_unless(name, all.iter().all(|one| one.function.is_outside));
                }
                Type::Function
            }
            Some(Answer::Missing) | None if is_alone && builtins::is_function(text) => {
                self.say(name, None);
                Type::Function
            }
            Some(_) => {
                self.open(name);
                Type::Unknown
            }
            None => {
                self.nothing(name, &[Space::Variables, Space::Functions], within);
                Type::Unknown
            }
        }
    }

    fn nested(&self, name: Node<'a>) -> Vec<&Nested> {
        let text = self.text(name);
        if self.is_broken_between(text, 0, name) {
            return Vec::new();
        }
        self.scopes
            .functions(text, name.start_byte(), self.level, self.view.budget())
    }

    fn direct_receiver(&self, name: Node<'a>) -> Option<Receiver> {
        let scope = self.specialization?;
        if name.kind() != "identifier" || !self.said.contains(&name.start_byte()) {
            return None;
        }
        let local = self.local(name)?;
        if local.kind != Kind::Variable || local.ty != Type::Unknown {
            return None;
        }
        Some((scope, local.number))
    }

    fn receiver(&self, name: Node<'a>) -> Option<Receiver> {
        let (scope, number) = self.direct_receiver(name)?;
        let source = self.copies.get(&number).copied().unwrap_or(number);
        Some((scope, source))
    }

    fn generic(&self, (_, number): Receiver) -> Option<&Generic> {
        self.generic_parameters.get(&self.locals[number as usize])
    }

    fn argument(&self, receiver: Receiver) -> Option<Argument> {
        self.generic(receiver)?.position
    }

    fn constructed(&self, receiver: Receiver) -> bool {
        matches!(self.argument(receiver), Some(Argument::Type(_)))
    }

    /// Observations belong to a particular parameter binding in this specialization.
    /// A miss is also a dependency: editing a caller can supply the first owner.
    fn observed(&self, receiver: Receiver) -> Option<FxHashSet<Key>> {
        let &function = self.functions.get(&receiver.0)?;
        let position = self.argument(receiver)?;
        let Answer::Arguments(keys) = self.view.ask(Question::Arguments { function, position })?
        else {
            return None;
        };
        self.view.budget().spend(keys.len()).then(|| {
            keys.iter()
                .filter_map(|key| match key {
                    Witness::Struct(of) => Some(*of),
                    Witness::Result { .. } => None,
                })
                .collect()
        })
    }

    /// Wait for all constraints, including later conflicts. Only revisit ambiguous
    /// field chains, never use their inferred types to select another overload.
    fn link_pending_fields(&mut self) {
        let owners = std::mem::take(&mut self.owners);
        for (receiver, mut node) in std::mem::take(&mut self.pending_fields) {
            if !self.view.budget().spend(1) {
                break;
            }
            let mut owner = owners.get(&receiver);
            let mut ty = None::<Type>;
            // Caller evidence never overrides local constraints or supplies a precise
            // type. Follow each observed owner's declared fields independently.
            let mut possible = FxHashSet::default();
            if owner.is_none_or(|owner| owner.ty.is_none())
                && let Some(keys) = self.observed(receiver)
            {
                possible = keys;
            }
            while (owner.is_some() || ty.is_some() || !possible.is_empty())
                && self.view.budget().spend(1)
                && let Some(field) = node.child_by_field_name("field")
                && !self.said.contains(&field.start_byte())
            {
                // A shorter prefix may already have supplied a conflicting member type.
                if let Some(expected) = owner.and_then(|owner| owner.ty.as_ref()) {
                    if ty.as_ref().is_some_and(|of| of.target() != expected) {
                        break;
                    }
                    ty = Some(expected.clone());
                }
                owner = owner.and_then(|owner| owner.fields.get(self.text(field)));
                if let Some(of) = &ty {
                    if !matches!(of.target(), Type::Named(named) if !named.is_enum) {
                        break;
                    }
                    ty = Some(self.member(of, field));
                } else if !possible.is_empty() {
                    let name = Name::of(self.text(field));
                    for of in std::mem::take(&mut possible) {
                        let Some(Answer::Member(member)) =
                            self.view.ask(Question::Member { of, name })
                        else {
                            continue;
                        };
                        if member.is_outside
                            || owner
                                .and_then(|o| o.ty.as_ref())
                                .is_some_and(|expected| !expected.is_same(member.ty.target()))
                        {
                            continue;
                        }
                        if let Some(at) = self.reference_range(field) {
                            self.out.refer(at.clone(), member.key);
                            self.out.open_candidate(at.start, member.key);
                        }
                        if let Type::Named(next) = member.ty.target()
                            && !next.is_enum
                            && !next.is_outside
                        {
                            possible.insert(next.key);
                        }
                    }
                }
                let Some(next) = node.parent().filter(|n| n.kind() == "field_expression") else {
                    break;
                };
                node = next;
            }
        }
    }

    /// `Shape.Circle` or `value.field`
    fn field_access(&mut self, node: Node<'a>) -> Type {
        let Some(field) = node.child_by_field_name("field") else {
            return self.field(node, "value");
        };
        let Some(value) = node.child_by_field_name("value") else {
            return Type::Unknown;
        };
        if matches!(value.kind(), "identifier" | "scoped_identifier") {
            let (_, name) = split_name(value);
            let text = self.text(name);
            let is_alone = value.kind() == "identifier";
            let is_local = is_alone && (self.scopes.local(text).is_some() || self.is_hidden(text));
            if !is_local {
                match self.enum_name(value) {
                    Some(Type::Unknown) => {
                        self.within(value);
                        return Type::Unknown;
                    }
                    Some(of) => {
                        self.variant(&of, field);
                        return of;
                    }
                    None => {}
                }
            }
        }
        let of = self.value(value);
        let of = if has_gap(node) { Type::Unknown } else { of };
        if of == Type::Unknown
            && value.kind() == "identifier"
            && let Some(local) = self.local(value)
            && let Kind::Payload(variant) = local.kind
        {
            if !has_gap(node) {
                self.possible_member(variant, field);
            }
            return Type::Unknown;
        }
        // Even a unique field name cannot establish which `T` was constructed.
        if of == Type::Unknown
            && let Some(receiver) = self.receiver(value)
            && self.constructed(receiver)
        {
            self.pending_fields.push((receiver, node));
            return Type::Unknown;
        }
        self.member(&of, field)
    }

    /// A variable shadows a same-named enum. A possible enum with no unique target
    /// yields `Some(Type::Unknown)` rather than ruling out variant syntax.
    fn enum_name(&mut self, node: Node<'a>) -> Option<Type> {
        let (namespace, name) = split_name(node);
        let text = self.text(name);
        let within = match namespace {
            None => Within::from(self.namespace),
            Some(None) => Within::only(""),
            Some(Some(namespace)) => {
                let namespace = self.text(namespace);
                let target = self.aliases.get(namespace).map(|(target, _)| *target);
                Within::only(target.unwrap_or(namespace))
            }
        };
        let question = Question::Type {
            file: self.file,
            within,
            name: Name::of(text),
        };
        let qualified_enum = match self.view.ask(question)? {
            Answer::Type(info) => {
                if !matches!(&info.ty, Type::Named(named) if named.is_enum) {
                    return None;
                }
                namespace.is_some() && !info.is_outside
            }
            _ => false,
        };
        let shadowed = match self.ask_variable(text, within) {
            None => false,
            // An unresolved import can make every variable lookup unclear. A
            // qualified enum cannot be shadowed from another namespace (§11.1).
            Some(Answer::Unclear) if qualified_enum => self
                .view
                .ask(Question::Declared {
                    file: self.file,
                    space: Space::Variables,
                    namespace: within.own,
                    name: Name::of(text),
                })
                .is_some(),
            Some(_) => true,
        };
        (!shadowed).then(|| self.type_name(node, &[]))
    }

    fn member(&mut self, of: &Type, name: Node<'a>) -> Type {
        self.member_types(of, name).0
    }

    /// Returns both the instantiated field type and its generic declaration, when available.
    fn member_types(&mut self, of: &Type, name: Node<'a>) -> (Type, Option<&'v Type>) {
        let text = self.text(name);
        // `const for <N, A> in fields<T>` declares names for fields.
        if let Some(local) = self
            .expression_local(name)
            .filter(|local| matches!(local.kind, Kind::Field(_)))
        {
            let number = local.number;
            self.say(name, Some(Target::Local(number)));
            return (Type::Unknown, None);
        }
        let (key, arguments) = match of.target() {
            Type::Named(named) if !named.is_enum => (named.key, &named.arguments),
            Type::Variant(variant) => (variant.key, &variant.of.arguments),
            Type::List(_) if builtins::is_property(text) => {
                self.say(name, None);
                return (Type::I64, None);
            }
            Type::Unknown | Type::Parameter(_) | Type::Element(_) => return self.any_member(name),
            _ => {
                self.open(name);
                return (Type::Unknown, None);
            }
        };
        let question = Question::Member {
            of: key,
            name: Name::of(text),
        };
        match self.view.ask(question) {
            Some(Answer::Member(member)) => {
                self.link(name, member.key, member.is_outside);
                (member.ty.with(arguments), Some(&member.ty))
            }
            _ => {
                self.open(name);
                (Type::Unknown, None)
            }
        }
    }

    /// An unknown receiver requires a unique field across programs and no competing
    /// built-in property such as `len`.
    fn any_member(&mut self, name: Node<'a>) -> (Type, Option<&'v Type>) {
        let text = self.text(name);
        let is_property = builtins::is_property(text);
        let question = Question::AnyMember {
            file: self.file,
            is_variant: false,
            name: Name::of(text),
        };
        match self.view.ask(question) {
            Some(Answer::Member(member)) if !is_property => {
                self.link(name, member.key, member.is_outside);
                return (member.ty.with(&[]), None);
            }
            Some(Answer::Missing) | None if is_property => {
                self.say(name, None);
                return (Type::I64, None);
            }
            Some(_) => {
                // Defer ambiguous chains from their first field. The final open-name
                // pass handles any parts whose owner remains unknown.
                if let Some(node) = name.parent().filter(|n| n.kind() == "field_expression") {
                    if let Some(receiver) = node
                        .child_by_field_name("value")
                        .and_then(|n| self.receiver(n))
                    {
                        self.pending_fields.push((receiver, node));
                    }
                } else {
                    self.open(name);
                }
            }
            None => self.nothing(name, &[Space::Fields], Within::from("")),
        }
        (Type::Unknown, None)
    }

    // --- Calls ---

    /// An importer may supply a namespace extension or another ordinary overload.
    /// Only a single generic binding can select among distinct project types.
    fn generic_dispatch(
        &self,
        call: Node<'a>,
        arguments: &[Type],
        all: &[Candidate<'_>],
        fits: &[usize],
    ) -> bool {
        let Shared::Project(first) = all[fits[0]].signature else {
            return false;
        };
        let mut generic = entries(call, "arguments")
            .enumerate()
            .filter_map(|(i, arg)| {
                let position = self.generic(self.receiver(arg)?)?.position;
                (!matches!(position, Some(Argument::Type(_)))).then_some((i, position.is_none()))
            });
        let Some((position, untyped)) = generic.next() else {
            return false;
        };
        if generic.next().is_some() {
            return false;
        }
        let mut types = FxHashSet::default();
        let mut has_base = false;
        let mut has_extension = false;
        let common = &first.signature.parameters;
        // The dispatch argument and typed extension calls still require a possible
        // exact match. An unannotated parameter needs definite matches elsewhere.
        let accepts = |i: usize, param: &Parameter| {
            let Some(ty) = &param.ty else { return false };
            let arg = &arguments[i];
            match ty.fits(arg) {
                Some(fit) if i == position || !untyped => fit.best == EXACT,
                Some(Fit::EXACT) => true,
                Some(fit) if fit.worst == Some(CONVERTED) => matches!(
                    (ty, arg.target()), (Type::List(slice), Type::List(array))
                        if slice.kind == ListKind::Slice && slice.element == array.element
                ),
                _ => false,
            }
        };
        let mut shared = common.iter().enumerate();
        if shared.any(|(i, param)| i != position && !accepts(i, param)) {
            return false;
        }
        for &index in fits {
            let candidate = &all[index];
            let Shared::Project(function) = candidate.signature else {
                return false;
            };
            let parameters = &function.signature.parameters;
            if function.is_outside
                || function.namespace != first.namespace
                || parameters[..position] != common[..position]
                || parameters[position + 1..] != common[position + 1..]
                || !accepts(position, &parameters[position])
            {
                return false;
            }
            let Some(Type::Named(of)) = parameters[position].ty.as_ref().map(Type::target) else {
                return false;
            };
            if of.is_outside || !types.insert(of.key) {
                return false;
            }
            // Accept `Box<T>` and `Pair<T, U>`, not specializations such as `Box<bool>`.
            let params = &function.signature.type_parameters;
            if untyped {
                let mut parts = of.arguments.iter().enumerate();
                if parts.len() != params.len()
                    || !parts.all(|(i, ty)| *ty == Type::Parameter(i as u32))
                {
                    return false;
                }
            } else if !params.is_empty() {
                return false;
            }
            has_base |= !function.is_extension && candidate.is_everywhere;
            has_extension |= function.is_extension;
        }
        has_base && (untyped || has_extension)
    }

    /// In `s.f(op)`, specializing `s` also selects a namespace (§11.1). The
    /// all-namespace search supplies receiver types, not a merged overload set.
    fn generic_methods(
        &self,
        binding: Receiver,
        name: &str,
        mut call: Call,
        all: &[Candidate<'_>],
    ) -> Option<Vec<Key>> {
        let position = self.argument(binding)?;
        if call.has_block || !call.types.is_empty() || builtins::is_function(name) {
            return None;
        }
        // Keep the shared-protocol fallback for value parameters only. A local
        // constructed as `T { .. }` requires an actual explicit type argument.
        let name = Name::of(name);
        if matches!(position, Argument::Value(_))
            && let Some(targets) = self.method_targets(name, &mut call, all, None)
        {
            return Some(targets);
        }
        let observed = self.observed(binding)?;
        self.method_targets(name, &mut call, all, Some(&observed))
    }

    fn method_targets(
        &self,
        name: Name,
        call: &mut Call,
        all: &[Candidate<'_>],
        observed: Option<&FxHashSet<Key>>,
    ) -> Option<Vec<Key>> {
        let own = Name::of(self.namespace);
        // Exact argument matches check declaration identity even across namespaces.
        // A result alone has no such evidence, so keep it local to the generic body.
        let protocol_argument = call.arguments[1..]
            .iter()
            .any(|arg| matches!(arg.target(), Type::Named(of) if !of.is_outside));
        let mut targets = Vec::new();
        let mut common = None;
        for candidate in all {
            let Shared::Project(method) = candidate.signature else {
                return None;
            };
            let signature = &method.signature;
            let parameters = &signature.parameters;
            let Some(Type::Reference(receiver)) = parameters.first().and_then(|p| p.ty.as_ref())
            else {
                continue;
            };
            let Type::Named(of) = receiver.as_ref() else {
                continue;
            };
            if method.is_outside
                || of.is_outside
                || of.namespace != method.namespace
                || observed.is_some_and(|keys| !keys.contains(&of.key))
                || !of.arguments.is_empty()
                || !signature.type_parameters.is_empty()
                || parameters.len() != call.arguments.len()
            {
                continue;
            }
            // With a witnessed receiver declaration, ordinary definite conversions
            // are enough. Without one, keep the exact shared-protocol test.
            let mut args = parameters[1..].iter().zip(&call.arguments[1..]);
            if !args.all(|(p, arg)| match p.ty.as_ref().and_then(|ty| ty.fits(arg)) {
                Some(fit) if observed.is_some() => fit.worst.is_some(),
                Some(Fit::EXACT) => true,
                _ => false,
            }) {
                continue;
            }
            // A same-named field makes the method syntax invalid (§7.1).
            let field = Question::Member { of: of.key, name };
            if !of.is_enum && self.view.ask(field).is_some() {
                continue;
            }
            // Replay ordinary lookup for the proposed receiver, including
            // definition-site shadowing of global functions.
            let mut within = Within::from(self.namespace);
            within.look_at(receiver);
            if observed.is_some() && within.receiver.is_some() {
                // This method is in the receiver's own namespace. Lower-priority
                // fallbacks from programs without that namespace cannot compete.
                within.own = None;
                within.is_global = false;
            }
            let question = Question::Functions {
                file: self.file,
                within,
                name,
            };
            let visible = match self.view.ask(question) {
                Some(Answer::Functions(visible)) if !visible.has_more => visible,
                // A bad specialization cannot invalidate an independently observed one.
                _ if observed.is_some() => continue,
                _ => return None,
            };
            let signatures = visible
                .all
                .iter()
                .map(|one| &one.function.signature)
                .collect::<Vec<_>>();
            if !self.view.budget().spend(call.steps(&signatures)) {
                return None;
            }
            call.arguments[0] = receiver.as_ref().clone();
            match choose(call, &signatures, Rival::Nothing, |_| false) {
                Choice::One(index, _) if visible.all[index].function.key == method.key => {}
                Choice::One(..) | Choice::Nothing => continue,
                _ if observed.is_some() => continue,
                _ => return None,
            }
            if observed.is_some() {
                targets.push(method.key);
                continue;
            }
            // Check the protocol only after overload selection (§7.1). Without a
            // named protocol type, accept a slice-and-scalar observer, a comparison
            // of like-typed slices or an indexed byte-slice reader, not scalars alone.
            let shared = &parameters[1..];
            let is_slice = |p: &Parameter| matches!(&p.ty, Some(Type::List(list)) if list.kind == ListKind::Slice);
            let observer = signature.results.is_empty()
                && shared.iter().any(|p| matches!(p.ty, Some(Type::Scalar(_))))
                && shared.iter().any(is_slice);
            let comparison = signature.results == [Type::BOOL]
                && matches!(shared, [a, b] if is_slice(a) && a.ty == b.ty);
            let reader = matches!(shared, [index] if index.ty == Some(Type::I64))
                && matches!(signature.results.as_slice(), [Type::List(list)]
                    if list.kind == ListKind::Slice && *list.element == Type::Scalar(Scalar::U8));
            if !protocol_argument
                && !observer
                && !comparison
                && !reader
                && !matches!(signature.results.as_slice(), [Type::Named(result)]
                    if !result.is_outside && result.namespace == own && result.arguments.is_empty())
            {
                return None;
            }
            let contract = (shared, &signature.results);
            if common
                .replace(contract)
                .is_some_and(|first| first != contract)
            {
                return None;
            }
            targets.push(method.key);
        }
        // Even a single observed specialization is evidence, never a precise link.
        (targets.len() > 1 || observed.is_some() && !targets.is_empty()).then_some(targets)
    }

    fn dispatch_tag(&mut self, call: Node<'a>, function: Node<'a>, position: usize) -> Option<Key> {
        let receiver = function.child_by_field_name("value");
        let mut arguments = receiver.into_iter().chain(entries(call, "arguments"));
        let name = arguments
            .nth(position)
            .filter(|name| name.kind() == "identifier")?;
        let local = self.local(name)?;
        let tag = self.tags.get_mut(&local.number)?;
        if tag.pending != Some(name.start_byte()) {
            return None;
        }
        tag.pending = None;
        tag.key.filter(|_| Some(tag.block) == self.body)
    }

    fn results(&mut self, node: Node<'a>) -> Vec<Type> {
        if node.kind() != "call_expression" {
            return vec![self.value(node)];
        }
        // Some callers bypass `value`, so charge recursion here too.
        let budget = self.view.budget();
        budget.deeper(|| self.call(node)).unwrap_or_default()
    }

    fn call(&mut self, node: Node<'a>) -> Vec<Type> {
        let types = self.all_types(entries(node, "type_arguments"));
        let trailing = node.child_by_field_name("trailing");
        let Some(function) = node.child_by_field_name("function") else {
            return Vec::new();
        };
        let mut arguments = Vec::new();
        let mut receiver = None;
        let name = match function.kind() {
            "identifier" | "scoped_identifier" => function,
            "field_expression" => {
                let Some(name) = function.child_by_field_name("field") else {
                    return Vec::new();
                };
                let of = self.field(function, "value");
                receiver = Some(of.clone());
                arguments.push(of);
                name
            }
            _ => {
                self.value(function);
                entries(node, "arguments").for_each(|value| _ = self.value(value));
                trailing
                    .into_iter()
                    .for_each(|block| self.function_value(block, None));
                return Vec::new();
            }
        };
        for value in entries(node, "arguments") {
            arguments.push(self.value(value));
        }
        let call = Call {
            types,
            arguments,
            has_block: trailing.is_some(),
            has_receiver: receiver.is_some(),
        };
        let (name, callee) = self.callee(name, receiver.as_ref());
        let text = self.text(name);
        let mut results = Vec::new();
        let mut receives = None;
        match callee {
            Callee::Functions {
                all,
                rival,
                is_outside,
            } => {
                let signatures = all.iter().map(|candidate| &*candidate.signature);
                let signatures = signatures.collect::<Vec<_>>();
                let list = node.child_by_field_name("arguments");
                let is_broken =
                    has_gap(node) || has_gap(function) || list.is_some_and(|list| list.has_error());
                let can_choose = !is_broken && self.view.budget().spend(call.steps(&signatures));
                let binding =
                    if receiver == Some(Type::Unknown) && !self.generic_parameters.is_empty() {
                        function
                            .child_by_field_name("value")
                            .and_then(|value| self.receiver(value))
                    } else {
                        None
                    };
                // A lone method or generic wrapper is not a definite match for `T`.
                let choice = if can_choose && !binding.is_some_and(|r| self.constructed(r)) {
                    choose(&call, &signatures, rival, |i| {
                        // Only a direct parameter keeps its reference, not an inferred copy.
                        entries(node, "arguments")
                            .nth(i)
                            .and_then(|arg| self.direct_receiver(arg))
                            .and_then(|r| self.generic(r))
                            .is_some_and(|generic| generic.is_reference)
                    })
                } else {
                    Choice::Unclear
                };
                match choice {
                    Choice::One(position, types) => {
                        let one = &all[position];
                        let all = one.signature.results.iter();
                        results = all.map(|ty| ty.with(&types)).collect();
                        if one.is_everywhere {
                            // A named reference fixes its argument's owner, not its tag.
                            let receiver = function.child_by_field_name("value");
                            let args = receiver.into_iter().chain(entries(node, "arguments"));
                            for ((arg, ty), parameter) in
                                args.zip(&call.arguments).zip(&one.signature.parameters)
                            {
                                if *ty == Type::Unknown
                                    && let Some(Type::Reference(of)) = &parameter.ty
                                    && !matches!(
                                        of.as_ref(),
                                        Type::Parameter(_) | Type::Unknown | Type::Element(_)
                                    )
                                {
                                    self.constrain(arg, &of.with(&types));
                                }
                            }
                            receives = passed(&one.signature, &types);
                            self.say(name, one.target);
                        } else {
                            self.open_unless(name, is_outside);
                        }
                    }
                    // Enum dispatch depends on the runtime variant.
                    Choice::Cases(position, cases) => {
                        let tag = self.dispatch_tag(node, function, position);
                        results = all[cases[0].1].signature.results.clone();
                        if !cases.iter().all(|(_, case)| all[*case].is_everywhere) {
                            self.open(name);
                        } else if let Some(tag) = tag {
                            match cases.iter().find(|(key, _)| *key == tag) {
                                Some((_, case)) => self.say(name, all[*case].target),
                                None => self.open(name),
                            }
                        } else {
                            cases
                                .iter()
                                .for_each(|(_, case)| self.say(name, all[*case].target));
                        }
                    }
                    Choice::Nothing if matches!(rival, Rival::BuiltIn { .. }) => {
                        self.say(name, None);
                        results = builtins::results(text, &call.types, &call.arguments);
                    }
                    Choice::Alternatives(fits)
                        if !self.generic_parameters.is_empty()
                            && self.view.budget().spend(call.steps(&signatures))
                            && self.generic_dispatch(node, &call.arguments, &all, &fits) =>
                    {
                        for index in fits {
                            self.say(name, all[index].target);
                        }
                    }
                    Choice::Unclear if can_choose => {
                        if let Some(binding) = binding
                            && self.view.budget().spend(call.steps(&signatures))
                            && let Some(targets) = self.generic_methods(binding, text, call, &all)
                        {
                            // Lookup proves which method each receiver would select,
                            // not which specializations the program instantiates.
                            if let Some(at) = self.reference_range(name) {
                                for key in targets {
                                    self.out.refer(at.clone(), key);
                                    self.out.open_candidate(at.start, key);
                                }
                            }
                        } else {
                            self.open_unless(name, is_outside);
                        }
                    }
                    Choice::Nothing | Choice::Unclear | Choice::Alternatives(_) => {
                        self.open_unless(name, is_outside)
                    }
                }
            }
            Callee::BuiltIn => {
                self.say(name, None);
                results = builtins::results(text, &call.types, &call.arguments);
            }
            Callee::Nothing(within) => self.nothing(name, &[Space::Functions], within),
            Callee::Unclear => self.open(name),
            Callee::Said => {}
        }
        trailing
            .into_iter()
            .for_each(|block| self.function_value(block, receives.as_deref()));
        results
    }

    /// Resolves the callee before ranking overloads. `receiver` is the type of `x` in `x.f()`.
    fn callee(&mut self, node: Node<'a>, receiver: Option<&Type>) -> (Node<'a>, Callee<'v>) {
        let (name, mut within, is_alone) = self.within(node);
        let text = self.text(name);
        if receiver.is_some_and(Type::is_array) && builtins::is_of_arrays(text) {
            return (name, Callee::BuiltIn);
        }
        if is_alone {
            // `x.f()` does not look at variables.
            let local = self.local(name);
            let local = local.filter(|local| receiver.is_none() || local.kind.is_type_parameter());
            if let Some(local) = local {
                self.refer_local(name, &local);
                return (name, Callee::Said);
            }
            let nested = self.nested(name);
            if !nested.is_empty() {
                let all = nested.into_iter().map(|function| Candidate {
                    signature: Shared::Nested(Rc::clone(&function.signature)),
                    target: Some(Target::Local(function.number)),
                    is_everywhere: true,
                });
                let callee = Callee::Functions {
                    all: all.collect(),
                    rival: Rival::Nothing,
                    is_outside: false,
                };
                return (name, callee);
            }
            if self.is_hidden(text) {
                return (name, Callee::Unclear);
            }
        }
        let is_built_in = within.is_global && builtins::is_function(text);
        if let Some(receiver) = &receiver {
            within.anywhere = !within.look_at(receiver);
        }
        let question = Question::Functions {
            file: self.file,
            within,
            name: Name::of(text),
        };
        let callee = match self.view.ask(question) {
            Some(Answer::Functions(functions)) => {
                let all = functions.all.iter().map(|overload| Candidate {
                    signature: Shared::Project(overload.function),
                    target: (!overload.function.is_outside)
                        .then_some(Target::Symbol(overload.function.key)),
                    is_everywhere: overload.is_everywhere,
                });
                let rival = if functions.has_more {
                    Rival::Unknown
                } else if is_built_in {
                    Rival::BuiltIn {
                        covers_all: functions.covers_all,
                    }
                } else {
                    Rival::Nothing
                };
                let is_outside = functions.all.iter().all(|one| one.function.is_outside);
                Callee::Functions {
                    all: all.collect(),
                    rival,
                    is_outside: is_outside && !functions.has_more,
                }
            }
            Some(Answer::Missing) | None if is_built_in => Callee::BuiltIn,
            Some(_) => Callee::Unclear,
            None => Callee::Nothing(within),
        };
        (name, callee)
    }

    fn has_it(&self) -> bool {
        match self.scopes.local("it") {
            Some(local) => local.kind != Kind::Implicit,
            None => {
                self.scopes.has("it")
                    || self.is_hidden("it")
                    || self
                        .ask_variable("it", Within::from(self.namespace))
                        .is_some()
            }
        }
    }

    /// Explicit block parameters get local definitions. An implicit `it` has
    /// no declaration site, so its reads use the block-parameter marker instead.
    fn function_value(&mut self, node: Node<'a>, receives: Option<&[Type]>) {
        let start = self.scopes.open();
        let mut names = 0;
        for parameter in entries(node, "parameters") {
            let written = parameter.child_by_field_name("type").map(|ty| self.ty(ty));
            let ty = written.or_else(|| receives?.get(names).cloned());
            names += 1;
            if let Some(name) = parameter.child_by_field_name("name") {
                self.add_local(
                    name,
                    SymbolKind::Parameter,
                    Kind::Variable,
                    ty.unwrap_or(Type::Unknown),
                );
            }
        }
        // A known zero-argument block leaves an outer `it` visible. Unknown
        // arity cannot distinguish a new implicit parameter from that binding.
        if names == 0 && receives.is_none_or(|receives| !receives.is_empty()) {
            let is_unclear = receives.is_none() && self.has_it();
            let ty = receives.and_then(|receives| receives.first()).cloned();
            let it = Local {
                number: 0,
                kind: if is_unclear {
                    Kind::Unclear
                } else {
                    Kind::Implicit
                },
                ty: ty.filter(|_| !is_unclear).unwrap_or(Type::Unknown),
            };
            self.scopes.add("it", it);
        }
        let outer = self.specialization;
        self.specialization = (!node.has_error()).then(|| node.start_byte());
        self.statements(node);
        self.specialization = outer;
        self.scopes.close(start);
    }
}
