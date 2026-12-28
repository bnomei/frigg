//! What a file declares.

use std::ops::Range;

use frigg_scip::{Budget, stored};
use frigg_syntax::Node;
use rustc_hash::FxHashMap;

use crate::syntax::{Damage, Items, all, entries, parse, split_name, text, variants};
use crate::types::{ListKind, Scalar};

stored! {
    pub struct Facts {
        /// Empty for the names outside of all namespaces.
        pub namespace: Box<str>,
        pub imports: Vec<Import>,
        pub items: Vec<Item>,
        /// Names in broken code that it could declare.
        pub damaged: Vec<Box<str>>,
        /// Whether broken code could load other files or name the namespace.
        pub can_have_imports: bool,
        pub can_have_members: bool,
    }

    pub struct Import {
        /// `a/b` for `import a.b;`
        pub path: Box<str>,
        pub from: ImportedFrom,
    }

    /// Where the compiler looks for an imported file.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum ImportedFrom {
        /// The directory of the importing file, as in `import .a;`.
        Beside,
        /// `import a from "../lib";` names the directory of a package, or a Git repository.
        Source(Box<str>),
        /// The directory of the program, then packages, then the standard library.
        Program,
    }

    pub struct Item {
        /// Only if the declaration writes one, as in `fn image::blur`.
        pub namespace: Option<Box<str>>,
        pub name: Box<str>,
        pub kind: ItemKind,
    }

    pub enum ItemKind {
        Struct { parameters: u32, fields: Vec<Field> },
        Enum { parameters: u32, variants: Vec<Variant> },
        Alias(Written),
        Function(Function),
        Variable(Written),
    }

    pub struct Field {
        pub name: Box<str>,
        pub ty: Written,
    }

    pub struct Variant {
        pub name: Box<str>,
        pub fields: Vec<Field>,
    }

    pub struct Function {
        pub type_parameters: Vec<TypeParameter>,
        pub parameters: Vec<Parameter>,
        /// Empty if the declaration does not say it.
        pub results: Vec<Written>,
    }

    pub struct TypeParameter {
        /// `<i64 N>`
        pub is_integer: bool,
        /// If it stands for a function: what the function that declares it passes to it. All calls
        /// for the first parameter, then for the second one, and so on. `None` if nothing calls it
        /// there, or not always with as many arguments.
        pub receives: Option<Vec<Vec<Written>>>,
    }

    pub struct Parameter {
        /// Every type can be given if there is none.
        pub ty: Option<Written>,
        pub has_default: bool,
    }

    /// A type as the code writes it.
    #[derive(Debug, Clone, PartialEq, Eq, Hash)]
    pub enum Written {
        Unknown,
        Scalar(Scalar),
        Number,
        Integer,
        Float,
        Function,
        /// A type parameter of the item.
        Parameter(u32),
        Named { name: Path, is_variable: bool, arguments: Vec<Written> },
        Variant { of: Box<Written>, name: Box<str> },
        List { kind: ListKind, element: Box<Written> },
        Reference(Box<Written>),
        Optional(Box<Written>),
        Element(Box<Written>),
        Field { of: Box<Written>, name: Box<str> },
        /// What a call returns first, or what it passes to its block.
        Call { call: Box<Called>, gives: Gives },
    }

    #[derive(Debug, Clone, PartialEq, Eq, Hash)]
    pub struct Called {
        pub function: Path,
        /// Whether it is `x.f()`, with `x` as the first argument.
        pub has_receiver: bool,
        pub types: Vec<Written>,
        pub arguments: Vec<Written>,
        pub has_block: bool,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub enum Gives {
        Result,
        /// The parameter of the block with this position.
        Passed(u32),
    }

    #[derive(Debug, Clone, PartialEq, Eq, Hash)]
    pub struct Path {
        /// Empty for `::name`.
        pub namespace: Option<Box<str>>,
        pub name: Box<str>,
    }
}

/// Types with more parts are not known, as in [`crate::types`].
const MAX_PARTS: usize = 64;

/// How far the type of a value is followed through `let a = b` and the like. This is only for
/// functions that take functions, where it is hardly ever more than three.
const MAX_STEPS: u32 = 16;

pub fn declare(source: &str, budget: &Budget) -> Option<Facts> {
    let tree = parse(source)?;
    let root = tree.root_node();
    let found = Items::of(root);
    let items = || found.all.iter().map(|item| item.node);
    let mut facts = Facts {
        namespace: "".into(),
        imports: Vec::new(),
        items: Vec::new(),
        damaged: Vec::new(),
        can_have_imports: false,
        can_have_members: false,
    };
    if root.has_error() && budget.spend(root.descendants().len()) {
        let mut damage = Damage::of(root, &found, source);
        damage.names.sort_unstable();
        damage.names.dedup();
        facts.damaged = damage.names.into_iter().map(Into::into).collect();
        facts.can_have_imports = damage.can_have_imports;
        facts.can_have_members = damage.can_have_members;
    }
    let mut aliases = FxHashMap::default();
    for item in items() {
        if !budget.spend(1) {
            return None;
        }
        let name = |field| {
            item.child_by_field_name(field)
                .map(|name| text(name, source))
        };
        match item.kind() {
            "namespace_declaration" => facts.namespace = name("name").unwrap_or_default().into(),
            "namespace_alias" => {
                if let (Some(alias), Some(target)) = (name("name"), name("target")) {
                    aliases.entry(alias).or_insert(target);
                }
            }
            "import_declaration" => facts.imports.extend(import(item, source)),
            _ => {}
        }
    }
    for node in items() {
        let reader = Reader {
            source,
            budget,
            aliases: &aliases,
            type_parameters: entries(node, "type_parameters")
                .filter_map(|parameter| parameter.child_by_field_name("name"))
                .map(|name| text(name, source))
                .collect(),
        };
        reader.item(node, &mut facts.items);
    }
    (!budget.is_spent()).then_some(facts)
}

fn import(node: Node<'_>, source: &str) -> Option<Import> {
    let path = node.child_by_field_name("path")?;
    let parts = path
        .named_children()
        .filter(|part| part.kind() == "identifier");
    let parts = parts.map(|part| text(part, source)).collect::<Vec<_>>();
    let from = match node.child_by_field_name("source") {
        Some(from) => ImportedFrom::Source(text(from, source).trim_matches('"').into()),
        None if node.children().any(|child| child.kind() == ".") => ImportedFrom::Beside,
        None => ImportedFrom::Program,
    };
    Some(Import {
        path: parts.join("/").into(),
        from,
    })
}

/// Reads the types in an item.
struct Reader<'a> {
    source: &'a str,
    budget: &'a Budget,
    /// Name and target of `namespace g = image;`
    aliases: &'a FxHashMap<&'a str, &'a str>,
    type_parameters: Vec<&'a str>,
}

/// What tells the type of a variable or parameter.
#[derive(Clone, Copy)]
enum Known<'a> {
    Type(Node<'a>),
    Value(Node<'a>),
    ElementOf(Node<'a>),
    /// A parameter of the block of a call.
    Passed(Node<'a>, u32),
    /// Nothing, or several things have the name.
    Unclear,
}

/// The parameters and variables of a function.
#[derive(Default)]
struct Variables<'a> {
    /// Where a name stands for several, only a look at the scopes could tell which one is meant.
    known: FxHashMap<&'a str, Known<'a>>,
    /// Parameters of blocks, which often have the same names. The calls are in the order of the
    /// text.
    of_blocks: FxHashMap<&'a str, Vec<(Range<usize>, Known<'a>)>>,
}

impl<'a> Variables<'a> {
    fn get(&self, name: &str, at: usize, budget: &Budget) -> Known<'a> {
        let known = self.known.get(name).copied();
        let blocks = self.of_blocks.get(name).map_or(&[][..], Vec::as_slice);
        if !budget.spend(blocks.len()) {
            return Known::Unclear;
        }
        let mut around = blocks.iter().rev().filter(|(block, _)| block.contains(&at));
        match (known, around.next()) {
            (Some(known), None) => known,
            (None, Some((_, known))) => *known,
            _ => Known::Unclear,
        }
    }
}

impl<'a> Reader<'a> {
    fn text(&self, node: Node<'_>) -> &'a str {
        text(node, self.source)
    }

    fn item(&self, node: Node<'_>, items: &mut Vec<Item>) {
        let parameters = self.type_parameters.len() as u32;
        let kind = match node.kind() {
            "struct_declaration" => ItemKind::Struct {
                parameters,
                fields: self.fields(node),
            },
            "enum_declaration" => {
                let variants = variants(node).filter_map(|variant| {
                    Some(Variant {
                        name: self.text(variant.child_by_field_name("name")?).into(),
                        fields: self.fields(variant),
                    })
                });
                ItemKind::Enum {
                    parameters,
                    variants: variants.collect(),
                }
            }
            "type_alias_declaration" => {
                ItemKind::Alias(self.written(node.child_by_field_name("type")))
            }
            "function_declaration" | "extern_member" => ItemKind::Function(self.function(node)),
            "variable_declaration" => {
                let ty = self.variable(node);
                for name in all(node, "name") {
                    items.extend(self.named(name, ItemKind::Variable(ty.clone())));
                }
                return;
            }
            _ => return,
        };
        let name = node.child_by_field_name("name");
        items.extend(name.and_then(|name| self.named(name, kind)));
    }

    fn named(&self, name: Node<'_>, kind: ItemKind) -> Option<Item> {
        let (namespace, name) = split_name(name);
        let namespace = namespace.map(|namespace| namespace.map_or("", |name| self.text(name)));
        self.budget.spend(1).then(|| Item {
            namespace: namespace.map(Into::into),
            name: self.text(name).into(),
            kind,
        })
    }

    fn fields(&self, node: Node<'_>) -> Vec<Field> {
        let fields = entries(node, "body").filter(|field| field.kind() == "field_declaration");
        let fields = fields.filter_map(|field| {
            Some(Field {
                name: self.text(field.child_by_field_name("name")?).into(),
                ty: self.written(field.child_by_field_name("type")),
            })
        });
        fields.collect()
    }

    fn variable(&self, node: Node<'_>) -> Written {
        if let Some(ty) = node.child_by_field_name("type") {
            return self.written(Some(ty));
        }
        let mut values = all(node, "value");
        let (Some(value), None) = (values.next(), values.next()) else {
            return Written::Unknown;
        };
        let is_constant = node.children().all(|child| child.kind() != "var");
        let ty = self.of_value(value, &Variables::default(), 0);
        if is_constant { ty } else { ty.stored() }
    }

    fn function(&self, node: Node<'_>) -> Function {
        let modifiers = node
            .children()
            .filter(|child| child.kind() == "function_modifier");
        let is_coroutine = modifiers
            .into_iter()
            .any(|modifier| self.text(modifier) == "coro");
        let parameters = entries(node, "parameters").filter(|child| child.kind() == "parameter");
        let parameters = parameters.map(|parameter| Parameter {
            ty: parameter
                .child_by_field_name("type")
                .map(|ty| self.written(Some(ty))),
            has_default: parameter.child_by_field_name("default").is_some(),
        });
        // Calling a coroutine gives something else.
        let results = all(node, "result").filter(|_| !is_coroutine);
        Function {
            parameters: parameters.collect(),
            results: results.map(|ty| self.written(Some(ty))).collect(),
            type_parameters: self.type_parameters(node),
        }
    }

    fn type_parameters(&self, node: Node<'_>) -> Vec<TypeParameter> {
        let parameters = entries(node, "type_parameters");
        let mut parameters = parameters
            .filter(|parameter| parameter.child_by_field_name("name").is_some())
            .map(|parameter| {
                let bound = parameter.child_by_field_name("bound");
                let bound = bound.filter(|bound| bound.kind() == "function_type");
                // The compiler takes the bound for a comment, but it is all there is if the body
                // does not call the function.
                let receives = bound.into_iter().flat_map(|bound| {
                    let types = bound
                        .named_children()
                        .filter(|ty| ty.field_name().is_none());
                    types.map(|ty| vec![self.written(Some(ty))])
                });
                let receives = receives.collect::<Vec<_>>();
                TypeParameter {
                    is_integer: parameter.kind() == "integer_parameter",
                    receives: Some(receives).filter(|receives| !receives.is_empty()),
                }
            })
            .collect::<Vec<_>>();
        let Some(body) = node
            .child_by_field_name("body")
            .filter(|_| !parameters.is_empty())
        else {
            return parameters;
        };
        let mut calls = vec![None::<Vec<Vec<Written>>>; parameters.len()];
        let mut is_unclear = vec![false; parameters.len()];
        let mut variables = None;
        for call in body.descendants() {
            if !self.budget.spend(1) {
                break;
            }
            let function = call
                .child_by_field_name("function")
                .filter(|_| call.kind() == "call_expression");
            let Some(function) = function.filter(|function| function.kind() == "identifier") else {
                continue;
            };
            let name = self.text(function);
            let Some(number) = self.type_parameters.iter().position(|one| *one == name) else {
                continue;
            };
            let variables = variables.get_or_insert_with(|| self.variables(node));
            let types = entries(call, "arguments").map(|value| self.of_value(value, variables, 0));
            let types = types.map(Written::stored).collect::<Vec<_>>();
            let calls = calls[number].get_or_insert_with(|| vec![Vec::new(); types.len()]);
            is_unclear[number] |= calls.len() != types.len();
            for (calls, ty) in calls.iter_mut().zip(types) {
                if self.budget.spend(calls.len()) && !calls.contains(&ty) {
                    calls.push(ty);
                }
            }
        }
        for (number, types) in calls.into_iter().enumerate() {
            if types.is_some() {
                parameters[number].receives = types.filter(|_| !is_unclear[number]);
            }
        }
        parameters
    }

    fn variables(&self, function: Node<'a>) -> Variables<'a> {
        let mut variables = Variables::default();
        for node in function.descendants() {
            if !self.budget.spend(1) {
                break;
            }
            let mut add = |name: Node<'_>, known| {
                let entry = variables.known.entry(self.text(name));
                entry
                    .and_modify(|known| *known = Known::Unclear)
                    .or_insert(known);
            };
            let ty = node.child_by_field_name("type").map(Known::Type);
            match node.kind() {
                "parameter" => {
                    all(node, "name").for_each(|name| add(name, ty.unwrap_or(Known::Unclear)));
                }
                "variable_declaration" => {
                    let mut values = all(node, "value");
                    let value = values.next().filter(|_| values.next().is_none());
                    let is_alone = all(node, "name").count() == 1;
                    let value = value.filter(|_| is_alone).map(Known::Value);
                    let known = ty.or(value).unwrap_or(Known::Unclear);
                    all(node, "name").for_each(|name| add(name, known));
                }
                "for_expression" => {
                    let list = node.child_by_field_name("iterable");
                    let list = list.filter(|list| list.kind() != "range_expression");
                    let known = ty.or(list.map(Known::ElementOf)).unwrap_or(Known::Unclear);
                    all(node, "name").for_each(|name| add(name, known));
                    all(node, "index").for_each(|name| add(name, Known::Unclear));
                }
                "variant_pattern" => {
                    all(node, "binding").for_each(|name| add(name, Known::Unclear));
                }
                "call_expression" => {
                    let Some(block) = node.child_by_field_name("trailing") else {
                        continue;
                    };
                    let mut names = Vec::new();
                    for (position, parameter) in entries(block, "parameters").enumerate() {
                        let ty = parameter.child_by_field_name("type").map(Known::Type);
                        let passed = Known::Passed(node, position as u32);
                        let name = parameter.child_by_field_name("name");
                        names.extend(name.map(|name| (self.text(name), ty.unwrap_or(passed))));
                    }
                    if names.is_empty() {
                        names.push(("it", Known::Passed(node, 0)));
                    }
                    for (name, known) in names {
                        let blocks = variables.of_blocks.entry(name).or_default();
                        blocks.push((block.byte_range(), known));
                    }
                }
                _ => {}
            }
        }
        variables
    }

    /// A call of a function that has a name.
    fn called(&self, call: Node<'_>, variables: &Variables<'_>, steps: u32) -> Option<Called> {
        let mut function = call.child_by_field_name("function")?;
        let mut arguments = Vec::new();
        let has_receiver = function.kind() == "field_expression";
        if has_receiver {
            let receiver = function.child_by_field_name("value")?;
            arguments.push(self.of_value(receiver, variables, steps));
            function = function.child_by_field_name("field")?;
        }
        let is_name = function.kind().ends_with("identifier");
        let function = is_name.then(|| self.path(function))?;
        // A type parameter can stand for a function.
        let is_parameter = self.type_parameters.contains(&&*function.name);
        if is_parameter && function.namespace.is_none() {
            return None;
        }
        let types = entries(call, "type_arguments").map(|ty| self.written(Some(ty)));
        let types = types.collect();
        let values = entries(call, "arguments");
        arguments.extend(values.map(|value| self.of_value(value, variables, steps)));
        Some(Called {
            function,
            has_receiver,
            types,
            arguments,
            has_block: call.child_by_field_name("trailing").is_some(),
        })
    }

    /// The type of a value, as far as the item tells.
    fn of_value(&self, value: Node<'_>, variables: &Variables<'_>, steps: u32) -> Written {
        if steps == MAX_STEPS || !self.budget.spend(1) {
            return Written::Unknown;
        }
        let follow = |value: Node<'_>| self.of_value(value, variables, steps + 1);
        let field = |field: &str| value.child_by_field_name(field);
        let given = |call: Node<'_>, gives| {
            let call = self.called(call, variables, steps + 1);
            call.map_or(Written::Unknown, |call| Written::Call {
                call: Box::new(call),
                gives,
            })
        };
        let ty = match value.kind() {
            "int_literal" | "char_literal" => Written::Integer,
            "float_literal" => Written::Float,
            "boolean_literal" => Written::Scalar(Scalar::Bool),
            "string_literal" | "raw_string_literal" => Written::List {
                kind: ListKind::Slice,
                element: Box::new(Written::Scalar(Scalar::U8)),
            },
            "parenthesized_expression" => value
                .named_children()
                .next()
                .map_or(Written::Unknown, follow),
            "cast_expression" => self.written(field("type")),
            "struct_literal" => {
                let of = self.named_type(field("name"), field("type_arguments"));
                match field("variant") {
                    Some(variant) => Written::Variant {
                        of: Box::new(of),
                        name: self.text(variant).into(),
                    },
                    None => of,
                }
            }
            "array_literal" => {
                let first = value.named_children().next();
                let element = first.filter(|first| first.field_name() != Some("capacity"));
                element.map_or(Written::Unknown, |element| Written::List {
                    kind: ListKind::Fixed,
                    element: Box::new(follow(element)),
                })
            }
            "unary_expression" => {
                let operator = field("operator").map(|operator| operator.kind());
                let operand = field("operand").map_or(Written::Unknown, follow);
                match operator {
                    Some("!") => Written::Scalar(Scalar::Bool),
                    Some("&") if operand != Written::Unknown => {
                        Written::Reference(Box::new(operand))
                    }
                    _ => operand,
                }
            }
            "index_expression" => match field("value").map_or(Written::Unknown, follow) {
                Written::Unknown => Written::Unknown,
                list => list.element(),
            },
            "slice_expression" => match field("value").map_or(Written::Unknown, follow) {
                Written::Unknown => Written::Unknown,
                list => Written::List {
                    kind: ListKind::Slice,
                    element: Box::new(list.element()),
                },
            },
            "call_expression" => given(value, Gives::Result),
            "field_expression" => match (field("value").map(follow), field("field")) {
                (Some(of), Some(name)) if of != Written::Unknown => Written::Field {
                    of: Box::new(of),
                    name: self.text(name).into(),
                },
                _ => Written::Unknown,
            },
            "identifier" => {
                match variables.get(self.text(value), value.start_byte(), self.budget) {
                    Known::Type(ty) => self.written(Some(ty)),
                    Known::Value(value) => follow(value).stored(),
                    Known::ElementOf(list) => match follow(list) {
                        Written::Unknown => Written::Unknown,
                        list => list.element(),
                    },
                    Known::Passed(call, position) => given(call, Gives::Passed(position)),
                    Known::Unclear => Written::Unknown,
                }
            }
            _ => Written::Unknown,
        };
        ty.if_small()
    }

    fn path(&self, node: Node<'_>) -> Path {
        let (namespace, name) = split_name(node);
        let namespace = namespace.map(|namespace| {
            let written = namespace.map_or("", |name| self.text(name));
            self.aliases.get(written).copied().unwrap_or(written)
        });
        Path {
            namespace: namespace.map(Into::into),
            name: self.text(name).into(),
        }
    }

    fn written(&self, ty: Option<Node<'_>>) -> Written {
        ty.map_or(Written::Unknown, |ty| self.read(ty).if_small())
    }

    fn named_type(&self, name: Option<Node<'_>>, arguments: Option<Node<'_>>) -> Written {
        let Some(name) = name else {
            return Written::Unknown;
        };
        let name = self.path(name);
        if name.namespace.is_none()
            && let Some(number) = self
                .type_parameters
                .iter()
                .position(|one| **one == *name.name)
        {
            return Written::Parameter(number as u32);
        }
        let arguments = arguments
            .into_iter()
            .flat_map(|arguments| arguments.named_children());
        Written::Named {
            name,
            is_variable: false,
            arguments: arguments.map(|argument| self.read(argument)).collect(),
        }
    }

    fn read(&self, node: Node<'_>) -> Written {
        let deeper = self.budget.deeper(|| {
            let field = |field: &str| node.child_by_field_name(field);
            let inner =
                |inner: Option<Node<'_>>| inner.map_or(Written::Unknown, |inner| self.read(inner));
            match node.kind() {
                "primitive_type" => {
                    scalar(self.text(node)).map_or(Written::Unknown, Written::Scalar)
                }
                "named_type" => self.named_type(field("name"), field("arguments")),
                "function_type" => Written::Function,
                "index_type" => Written::Number,
                "const_type" | "linear_type" | "parenthesized_type" => {
                    inner(node.named_children().next())
                }
                "array_type" | "slice_type" => Written::List {
                    kind: list_kind(node),
                    element: Box::new(inner(field("element"))),
                },
                "reference_type" => Written::Reference(Box::new(inner(field("target")))),
                "optional_type" => match inner(field("target")) {
                    Written::Number => Written::Number,
                    target => Written::Optional(Box::new(target)),
                },
                "variable_mode_type" => match inner(field("target")) {
                    Written::Named {
                        name, arguments, ..
                    } => Written::Named {
                        name,
                        is_variable: true,
                        arguments,
                    },
                    target => target,
                },
                "variant_type" => match field("variant") {
                    Some(variant) => Written::Variant {
                        of: Box::new(inner(field("target"))),
                        name: self.text(variant).into(),
                    },
                    None => Written::Unknown,
                },
                _ => Written::Unknown,
            }
        });
        deeper.unwrap_or(Written::Unknown)
    }
}

pub fn scalar(name: &str) -> Option<Scalar> {
    Some(match name {
        "bool" => Scalar::Bool,
        "varint" => Scalar::Varint,
        "i8" => Scalar::I8,
        "i16" => Scalar::I16,
        "i32" => Scalar::I32,
        "i64" => Scalar::I64,
        "u8" => Scalar::U8,
        "u16" => Scalar::U16,
        "u32" => Scalar::U32,
        "u64" => Scalar::U64,
        "f32" => Scalar::F32,
        "f64" => Scalar::F64,
        _ => return None,
    })
}

/// What is between the brackets of an array type or slice type.
pub fn list_kind(node: Node<'_>) -> ListKind {
    let has = |kind: &str| node.children().any(|child| child.kind() == kind);
    if node.kind() == "slice_type" {
        ListKind::Slice
    } else if has(">") {
        if has("<") {
            ListKind::Resizable
        } else {
            ListKind::Growing
        }
    } else if has("..") {
        ListKind::Limited
    } else if node.child_by_field_name("size").is_some() {
        ListKind::Fixed
    } else {
        ListKind::Sequential
    }
}

impl Written {
    fn element(self) -> Self {
        match self {
            Self::Reference(inner) | Self::Optional(inner) => inner.element(),
            Self::List { element, .. } => *element,
            other => Self::Element(Box::new(other)),
        }
    }

    /// The type of a variable that starts with a value of this type.
    fn stored(self) -> Self {
        match self {
            Self::Integer => Self::Scalar(Scalar::I64),
            Self::Float => Self::Scalar(Scalar::F64),
            other => other,
        }
    }

    fn if_small(self) -> Self {
        let mut left = MAX_PARTS;
        if self.takes(&mut left) {
            self
        } else {
            Self::Unknown
        }
    }

    fn takes(&self, left: &mut usize) -> bool {
        if *left == 0 {
            return false;
        }
        *left -= 1;
        match self {
            Self::Named { arguments, .. } => arguments.iter().all(|part| part.takes(left)),
            Self::Call { call, .. } => {
                let mut parts = call.types.iter().chain(&call.arguments);
                parts.all(|part| part.takes(left))
            }
            Self::Variant { of: inner, .. }
            | Self::Field { of: inner, .. }
            | Self::List { element: inner, .. }
            | Self::Reference(inner)
            | Self::Optional(inner)
            | Self::Element(inner) => inner.takes(left),
            _ => true,
        }
    }
}
