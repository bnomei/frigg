//! Goes through the code of a file and says what its names refer to.

use std::rc::Rc;

use frigg_scip::{Definition, Key, Name, SymbolKind, Target, View, Writer};
use frigg_syntax::Node;
use rustc_hash::{FxHashMap, FxHashSet};

use crate::Goose;
use crate::builtins;
use crate::calls::{Call, Choice, Rival, choose, passed};
use crate::facts::{list_kind, scalar};
use crate::project::{
    Answer, FileInfo, Import, Parameter, Question, Signature, Space, TypeParameter, Within,
};
use crate::scopes::{Kind, Local, Nested, Scopes};
use crate::syntax::{
    Item, Items, all, broken_variables, declared_names, entries, errors, first_gap, has_gap,
    is_misread, is_name, lost_function, names_at_gaps, parse, split_name, text,
};
use crate::types::{ListKind, Type};

pub fn resolve(path: &str, source: &str, view: &View<'_, Goose>, out: &mut Writer<'_, Goose>) {
    let Some(tree) = parse(source) else {
        // Nobody knows where the names are. Without a budget, the file counts as unfinished.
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
        blocks: 0,
        level: 0,
    };
    if code.is_damaged {
        code.at_gaps = names_at_gaps(root, source);
    }
    if let Some(Answer::File(info)) = view.ask(Question::File(code.file)) {
        code.file(path, root, info);
    }
    // Whatever was left out is not known: code that is broken or nested too deep, and everything
    // after the budget was spent.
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
    /// The namespace of the declaration.
    namespace: &'a str,
    /// Target and number of `namespace g = image;`
    aliases: FxHashMap<&'a str, (&'a str, u32)>,
    scopes: Scopes<'a>,
    /// What is around a default value. It cannot use these names, and they hide others.
    around: Option<Scopes<'a>>,
    /// Names in broken code of the item. They can be declared there.
    damaged: FxHashSet<&'a str>,
    /// Names in broken code before the item that could be the start of a function around it.
    damaged_around: FxHashSet<&'a str>,
    /// Variables that broken code of the item could declare, and where.
    broken_variables: FxHashMap<&'a str, Vec<usize>>,
    /// The names next to a word or value that the parser left out, and whether that comes before the
    /// name.
    at_gaps: FxHashMap<usize, bool>,
    /// Whether anything is broken. A brace too many can end a function too early, and then the rest
    /// of it does not see what the function declares.
    is_damaged: bool,
    /// Where another function begins in the broken code of the item. The names after that are not
    /// known.
    end: usize,
    /// Starts of the names about which something was said.
    said: FxHashSet<usize>,
    /// Where the names with the numbers of local ones are declared.
    locals: Vec<usize>,
    /// Number for the next block, and how many functions are around the code.
    blocks: u32,
    level: u32,
}

/// The head of a function, for its body.
struct Head<'a> {
    signature: Rc<Signature>,
    type_parameters: Vec<(&'a str, Local)>,
    /// Names and types, as the body sees them.
    parameters: Vec<(Node<'a>, Type)>,
}

/// What a name stands for in a call.
enum Callee<'v> {
    Functions {
        all: Vec<Candidate<'v>>,
        rival: Rival,
        /// Whether all of them are from outside, and all that nobody knows.
        is_outside: bool,
    },
    /// Everything that there is to say about the name is said.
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
    Project(&'v Signature),
    Nested(Rc<Signature>),
}

impl std::ops::Deref for Shared<'_> {
    type Target = Signature;

    fn deref(&self) -> &Signature {
        match self {
            Self::Project(signature) => signature,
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
        // The errors between the brace around the items and the last one of them.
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
            // Every item starts from nothing.
            self.scopes.close(0);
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
            self.namespace = namespace;
        }
    }

    /// Collects the names in code that the parser did not understand.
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
            // The names in it are looked for in the same namespace.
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

    /// `reduce` and `par` are names for the parser, but not here.
    fn skip_words(&mut self, node: Node<'a>) {
        let words = node
            .children()
            .filter(|child| child.kind() == "identifier" && child.field_name().is_none());
        self.said.extend(words.map(|word| word.start_byte()));
    }

    fn say(&mut self, name: Node<'a>, target: Option<Target>) {
        let start = name.start_byte();
        self.said.insert(start);
        match target {
            _ if start >= self.end || self.at_gaps.contains_key(&start) => {
                self.out.open(name.byte_range());
            }
            Some(target) => self.out.refer(name.byte_range(), target),
            None => self.out.outside(name.byte_range()),
        }
    }

    fn link(&mut self, name: Node<'a>, key: Key, is_outside: bool) {
        self.say(name, (!is_outside).then_some(Target::Symbol(key)));
    }

    fn open(&mut self, name: Node<'a>) {
        self.said.insert(name.start_byte());
        self.out.open(name.byte_range());
    }

    /// For a name that no program with the file has. If the repository declares it for another
    /// program, or in another namespace, that can still be what it means: the compiler does not
    /// check a generic function that nobody calls, and lets a function use the types of the
    /// namespace that calls it.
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
            Kind::Implicit => self.say(name, None),
            Kind::Unclear => self.open(name),
            _ => self.say(name, Some(Target::Local(local.number))),
        }
    }

    /// For a name that stands for one of several things. If all of them are from outside, it does
    /// not matter which.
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

    /// From here on, nobody knows what the name stands for.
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

    /// The name itself and where to look for it. Says what the namespace before it is.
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

    /// The variable or type parameter that a name stands for, unless broken code after it could
    /// declare another one.
    fn local(&self, name: Node<'a>) -> Option<Local> {
        let text = self.text(name);
        let local = self.scopes.local(text)?;
        let start = self.locals.get(local.number as usize).copied().unwrap_or(0);
        (!self.is_broken_between(text, start, name)).then(|| local.clone())
    }

    /// Whether broken code between a place and a name could declare a variable for the name.
    fn is_broken_between(&self, text: &str, start: usize, name: Node<'a>) -> bool {
        let starts = self
            .broken_variables
            .get(text)
            .map_or(&[][..], Vec::as_slice);
        let next = starts.get(starts.partition_point(|other| *other <= start));
        next.is_some_and(|next| *next < name.start_byte())
    }

    /// Whether something that is not known can hide what other files declare.
    fn is_hidden(&self, name: &str) -> bool {
        let is_around = self.around.as_ref().is_some_and(|scopes| scopes.has(name));
        is_around || self.damaged.contains(name) || self.damaged_around.contains(name)
    }

    /// A variable outside of functions, unless only a missing file could have one.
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

    /// Says what the names in a type refer to, and what type it is.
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
                    // An index that can be missing is still no reference.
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
        let (name, within, is_alone) = self.within(node);
        let text = self.text(name);
        if is_alone {
            if let Some(local) = self.scopes.type_parameter(text) {
                let (number, ty) = (local.number, local.ty.clone());
                self.say(name, Some(Target::Local(number)));
                return ty;
            }
            if self.is_hidden(text) {
                self.open(name);
                return Type::Unknown;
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
                info.ty.with(arguments)
            }
            Some(_) => {
                self.open(name);
                Type::Unknown
            }
            None => {
                self.nothing(name, &[Space::Types], within);
                Type::Unknown
            }
        }
    }

    /// The variant of an enum, or the only one with the name if the enum is not known.
    fn variant(&mut self, of: &Type, name: Node<'a>) -> Type {
        let text = self.text(name);
        // `const for <N, V> in variants<Shape>` declares names for variants.
        if let Some(local) = self
            .scopes
            .local(text)
            .filter(|local| local.kind == Kind::Accessor)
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

    /// The variable, or the list in one, that an index belongs to.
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

    /// Declares type parameters. In the head of a function they stand for themselves, and in
    /// everything else for a type that is not known.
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
                kind: Kind::TypeParameter,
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
                let inside = ty.as_ref().map_or(Type::Unknown, |ty| ty.with(&[]));
                parameters.push((name, inside));
            }
            signature.parameters.push(Parameter {
                ty,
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

    /// The default values and the body of a function.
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
            // They only see what is outside of functions.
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
        let requires = node.child_by_field_name("requires");
        requires
            .into_iter()
            .for_each(|requires| _ = self.value(requires));
        let body = node.child_by_field_name("body");
        body.into_iter().for_each(|body| _ = self.block(body));
        self.level -= 1;
        self.scopes.close(start);
    }

    /// The code in a block, a `{ x => … }` or the like. Returns the type of its last value.
    fn block(&mut self, node: Node<'a>) -> Type {
        let start = self.scopes.open();
        let ty = self.statements(node);
        self.scopes.close(start);
        ty
    }

    fn statements(&mut self, node: Node<'a>) -> Type {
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
        last
    }

    fn declaration(&mut self, node: Node<'a>) {
        let written = node.child_by_field_name("type").map(|ty| self.ty(ty));
        let names = all(node, "name").collect::<Vec<_>>();
        let nodes = all(node, "value").collect::<Vec<_>>();
        let mut types = match *nodes {
            [value] if names.len() > 1 => self.results(value),
            _ => nodes.iter().map(|value| self.value(*value)).collect(),
        };
        let gap = first_gap(node);
        if gap.is_some() {
            types.clear();
        }
        types.resize(names.len(), Type::Unknown);
        let is_constant = node.children().all(|child| child.kind() != "var");
        for (name, ty) in names.into_iter().zip(types) {
            // In `let a == b` the parser leaves out `a ==`, and in `let a::b` it does not know that
            // no variable here has a namespace.
            if name.kind() != "identifier" || gap.is_some_and(|gap| gap < name.start_byte()) {
                let source = self.source;
                let names = name.descendants().filter(|part| is_name(*part, source));
                for name in names.map(|name| text(name, source)) {
                    self.damaged.insert(name);
                    self.add_unclear(name);
                }
                continue;
            }
            let ty = match (&written, ty) {
                (Some(ty), _) => ty.clone(),
                // It is still a constant that can take another type.
                (None, Type::Float) if is_constant => Type::Float,
                // `var list = [];`
                (None, Type::List(list)) if *list.element == Type::Unknown && !is_constant => {
                    Type::list(ListKind::Growing, Type::Unknown)
                }
                (None, ty) => ty.stored(),
            };
            self.variable(name, ty);
        }
        self.skip_words(node);
    }

    /// `const for <N, A> in fields<T>`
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
                    Kind::Variable,
                    Type::bytes(ListKind::Slice),
                ),
                ("fields" | "variants", 1) => (SymbolKind::Constant, Kind::Accessor, Type::Unknown),
                ("[", _) => (SymbolKind::Constant, Kind::Variable, ty.clone()),
                _ => (
                    SymbolKind::TypeParameter,
                    Kind::TypeParameter,
                    Type::Unknown,
                ),
            };
            self.add_local(name, symbol, kind, ty);
        }
    }

    // --- Values ---

    /// Says what the names in a value or statement refer to, and what type the value has.
    fn value(&mut self, node: Node<'a>) -> Type {
        let budget = self.view.budget();
        let ty = budget
            .deeper(|| self.read_value(node))
            .unwrap_or(Type::Unknown);
        if has_gap(node) { Type::Unknown } else { ty }
    }

    fn field(&mut self, node: Node<'a>, field: &str) -> Type {
        let value = node.child_by_field_name(field);
        value.map_or(Type::Unknown, |value| self.value(value))
    }

    fn read_value(&mut self, node: Node<'a>) -> Type {
        if node.start_byte() >= self.end || is_misread(node, self.view.budget()) {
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
                // `break` can leave it with a value too, which has the same type.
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
            // Nobody knows what is in it, so its names stay open.
            "ERROR" => Type::Unknown,
            kind => {
                let mut last = Type::Unknown;
                for child in node.named_children() {
                    last = self.value(child);
                }
                if kind == "parenthesized_expression" {
                    last
                } else {
                    Type::Unknown
                }
            }
        }
    }

    /// Goes through `a + b + c` from the left without calling itself for every operator.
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
        let mut ty = name.map_or(Type::Unknown, |name| self.type_name(name, &types));
        if let Some(variant) = node.child_by_field_name("variant") {
            ty = self.variant(&ty, variant);
        }
        let Some(body) = node.child_by_field_name("body") else {
            return ty;
        };
        let count = match &ty {
            Type::Named(named) => named.arguments.len(),
            Type::Variant(variant) => variant.of.arguments.len(),
            _ => 0,
        };
        let mut found = if types.is_empty() {
            vec![Type::Unknown; count]
        } else {
            Vec::new()
        };
        self.initializers(body, &ty, &mut found);
        if found.is_empty() {
            return ty;
        }
        // The fields tell what the type parameters stand for.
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
                    if let Some((_, Some(generic))) =
                        field.map(|field| self.member_types(of, field))
                    {
                        generic.bind(&value, found);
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
        budget.deeper(|| self.initializers(list, of, found));
    }

    fn condition(&mut self, node: Node<'a>) -> Type {
        let mut ty = None;
        let mut next = Some(node);
        // There can be hundreds of `else if` after each other.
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

    fn selection(&mut self, node: Node<'a>) -> Type {
        let value = self.field(node, "value");
        let mut ty = None;
        for arm in node
            .named_children()
            .filter(|child| child.field_name().is_none())
        {
            self.arm(arm, &value, &mut ty);
        }
        ty.unwrap_or(Type::Unknown)
    }

    fn arm(&mut self, arm: Node<'a>, value: &Type, ty: &mut Option<Type>) {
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
            }
            _ => {}
        }
        self.scopes.close(start);
    }

    fn pattern(&mut self, pattern: Node<'a>, value: &Type) {
        if pattern.kind() == "variant_pattern" {
            let variant = pattern.child_by_field_name("variant");
            let payload = variant.map_or(Type::Unknown, |variant| self.variant(value, variant));
            let binding = pattern.child_by_field_name("binding");
            binding
                .into_iter()
                .for_each(|name| self.variable(name, payload.clone()));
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
    fn variant_or_constant(&mut self, name: Node<'a>, value: &Type, can_be_variant: bool) {
        match value.target() {
            Type::Named(named) if named.is_enum => _ = self.variant(value, name),
            Type::Unknown | Type::Parameter(_) | Type::Element(_) if can_be_variant => {
                let text = self.text(name);
                let variant = Question::AnyMember {
                    file: self.file,
                    is_variant: true,
                    name: Name::of(text),
                };
                let is_constant = self.scopes.has(text)
                    || self.is_hidden(text)
                    || self
                        .ask_variable(text, Within::from(self.namespace))
                        .is_some();
                match (self.view.ask(variant).is_some(), is_constant) {
                    (true, false) => _ = self.variant(value, name),
                    (true, true) => self.open(name),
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

    /// A name that stands for a value.
    fn name(&mut self, node: Node<'a>) -> Type {
        let (name, within, is_alone) = self.within(node);
        let text = self.text(name);
        if is_alone {
            if let Some(local) = self.local(name) {
                self.refer_local(name, &local);
                return match local.kind {
                    // A type is no value, so this is a function.
                    Kind::TypeParameter => Type::Function,
                    _ => local.ty,
                };
            }
            match *self.nested(name) {
                [] => {}
                [function] => {
                    let number = function.number;
                    self.say(name, Some(Target::Local(number)));
                    return Type::Function;
                }
                // It stands for all of them, and only the calls tell which one is used.
                _ => {
                    self.open(name);
                    return Type::Function;
                }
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
                match &*functions.all {
                    [only] if only.is_everywhere && !functions.has_more => {
                        self.link(name, only.function.key, only.function.is_outside);
                    }
                    all => {
                        let is_outside = all.iter().all(|one| one.function.is_outside);
                        self.open_unless(name, is_outside && !functions.has_more);
                    }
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

    /// The functions with this name in the functions around the code.
    fn nested(&self, name: Node<'a>) -> Vec<&Nested> {
        let text = self.text(name);
        if self.is_broken_between(text, 0, name) {
            return Vec::new();
        }
        self.scopes
            .functions(text, name.start_byte(), self.level, self.view.budget())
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
                        // Its name and that of the variant stay open.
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
        self.member(&of, field)
    }

    /// The enum that a name stands for, unless a variable has the same name. The type is not known
    /// if there could be an enum.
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
        let is_enum = match self.view.ask(question)? {
            Answer::Type(info) => matches!(&info.ty, Type::Named(named) if named.is_enum),
            _ => true,
        };
        (is_enum && self.ask_variable(text, within).is_none()).then(|| self.type_name(node, &[]))
    }

    fn member(&mut self, of: &Type, name: Node<'a>) -> Type {
        self.member_types(of, name).0
    }

    /// Links a field. Returns its type, and the same with the type parameters of the struct.
    fn member_types(&mut self, of: &Type, name: Node<'a>) -> (Type, Option<&'v Type>) {
        let text = self.text(name);
        // `const for <N, A> in fields<T>` declares names for fields.
        if let Some(local) = self
            .scopes
            .local(text)
            .filter(|local| local.kind == Kind::Accessor)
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

    /// A field of something that is not known. If only one struct of the program has a field with
    /// the name, nothing else can be meant.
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
            Some(_) => self.open(name),
            None => self.nothing(name, &[Space::Fields], Within::from("")),
        }
        (Type::Unknown, None)
    }

    // --- Calls ---

    /// The results of a call, or the value of anything else.
    fn results(&mut self, node: Node<'a>) -> Vec<Type> {
        if node.kind() != "call_expression" {
            return vec![self.value(node)];
        }
        // This is also called without `value` around it.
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
                let choice = if can_choose {
                    choose(&call, &signatures, rival)
                } else {
                    Choice::Unclear
                };
                match choice {
                    Choice::One(position, types) => {
                        let one = &all[position];
                        let all = one.signature.results.iter();
                        results = all.map(|ty| ty.with(&types)).collect();
                        receives = passed(&one.signature, &types);
                        match one.is_everywhere {
                            true => self.say(name, one.target),
                            false => self.open_unless(name, is_outside),
                        }
                    }
                    // The value decides which of them is called.
                    Choice::Cases(cases) => {
                        let cases = cases.iter().map(|case| &all[*case]).collect::<Vec<_>>();
                        results = cases[0].signature.results.clone();
                        if cases.iter().all(|case| case.is_everywhere) {
                            cases.iter().for_each(|case| self.say(name, case.target));
                        } else {
                            self.open(name);
                        }
                    }
                    Choice::Nothing if rival == Rival::BuiltIn => {
                        self.say(name, None);
                        results = builtins::results(text, &call.types, &call.arguments);
                    }
                    Choice::Nothing | Choice::Unclear => self.open_unless(name, is_outside),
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

    /// What the name in a call can stand for. `receiver` is the type of `x` in `x.f()`.
    fn callee(&mut self, node: Node<'a>, receiver: Option<&Type>) -> (Node<'a>, Callee<'v>) {
        let (name, mut within, is_alone) = self.within(node);
        let text = self.text(name);
        if receiver.is_some_and(Type::is_array) && builtins::is_of_arrays(text) {
            return (name, Callee::BuiltIn);
        }
        if is_alone {
            // `x.f()` does not look at variables.
            let local = self.local(name);
            let local =
                local.filter(|local| receiver.is_none() || local.kind == Kind::TypeParameter);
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
                    signature: Shared::Project(&overload.function.signature),
                    target: (!overload.function.is_outside)
                        .then_some(Target::Symbol(overload.function.key)),
                    is_everywhere: overload.is_everywhere,
                });
                let rival = if functions.has_more {
                    Rival::Unknown
                } else if is_built_in {
                    Rival::BuiltIn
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

    /// Whether the code around a block declares something with the name `it`.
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

    /// `{ x => … }` or `{ … it … }`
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
        // A block that gets nothing has no `it` of its own.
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
        self.statements(node);
        self.scopes.close(start);
    }
}
