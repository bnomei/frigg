//! Collect position-independent Goose declarations, imports and callback evidence.
//! Types can depend on call results or block parameters, so the file records
//! those dependencies before the project selects visible overloads.

use std::ops::Range;

use frigg_scip::{Budget, stored};
use frigg_syntax::Node;
use rustc_hash::FxHashMap;

use crate::syntax::{Damage, Items, all, entries, parse, split_name, text, variants};
use crate::types::{ListKind, Scalar};

stored! {
    pub struct Facts {
        /// Empty for the global namespace.
        pub namespace: Box<str>,
        pub imports: Vec<Import>,
        pub items: Vec<Item>,
        /// Possible declarations recovered from syntax errors.
        pub damaged: Vec<Box<str>>,
        /// Syntax errors may hide an import or namespace declaration.
        pub can_have_imports: bool,
        pub can_have_members: bool,
    }

    pub struct Import {
        /// `a/b` for `import a.b;`
        pub path: Box<str>,
        pub from: ImportedFrom,
    }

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
        /// Explicit namespace override, as in `fn image::blur`.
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
        /// Empty for implicit results and coroutine declarations.
        pub results: Vec<Written>,
        pub forwarded: Vec<Forwarded>,
    }

    #[derive(PartialEq)]
    pub struct Forwarded {
        pub call: Called,
        /// Direct identifier arguments only, keyed by their position in this call.
        /// Empty when the call supplies only explicit type evidence.
        pub sources: Vec<(u32, Origin)>,
    }

    #[derive(PartialEq)]
    pub enum Origin {
        /// A block argument or constructed local can supply an owner, not relay one.
        Direct,
        /// Position in the enclosing function's value parameters, not its type parameters.
        Parameter(u32),
        /// A bare nonlocal name, not a copy or expression with the same inferred type.
        Named,
        /// A single visible, ordinary nested function with a declared result.
        Nested { arity: u32, result: Box<Written> },
        /// A local or overload set that must not be outvoted by other callbacks.
        Unclear,
        /// Forwarded function value from the enclosing type parameter list.
        Callback(u32),
    }

    pub struct TypeParameter {
        /// `<i64 N>`
        pub is_integer: bool,
        /// Callback argument types grouped by position across calls in the body.
        /// Inconsistent arity yields `None`; an unused callback may supply a bound instead.
        pub receives: Option<Vec<Vec<Written>>>,
    }

    pub struct Parameter {
        /// `None` accepts any type.
        pub ty: Option<Written>,
        pub has_default: bool,
    }

    /// Unresolved type with file-local names and call dependencies.
    #[derive(Debug, Clone, PartialEq, Eq, Hash)]
    pub enum Written {
        Unknown,
        Scalar(Scalar),
        Number,
        Integer,
        Float,
        Function,
        /// Index into the enclosing item's type parameters.
        Parameter(u32),
        Named { name: Path, is_variable: bool, arguments: Vec<Written> },
        Variant { of: Box<Written>, name: Box<str> },
        List { kind: ListKind, element: Box<Written> },
        Reference(Box<Written>),
        Optional(Box<Written>),
        Element(Box<Written>),
        Field { of: Box<Written>, name: Box<str> },
        /// A result or an argument passed to a trailing block.
        Call { call: Box<Called>, gives: Gives },
        /// A callback argument can depend on a variable outside the function.
        Variable(Path),
    }

    #[derive(Debug, Clone, PartialEq, Eq, Hash)]
    pub struct Called {
        pub function: Path,
        /// Method syntax `x.f()` supplies `x` as the first argument.
        pub has_receiver: bool,
        pub types: Vec<Written>,
        pub arguments: Vec<Written>,
        pub has_block: bool,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub enum Gives {
        /// Zero-based result position, as in `let value, ok = read();`.
        Result(u32),
        /// Zero-based block parameter position.
        Passed(u32),
    }

    #[derive(Debug, Clone, PartialEq, Eq, Hash)]
    pub struct Path {
        /// Empty for `::name`.
        pub namespace: Option<Box<str>>,
        pub name: Box<str>,
    }
}

/// Bounds stored type size to match [`crate::types`].
const MAX_PARTS: usize = 64;

/// Limits assignment chains followed when inferring callback argument types.
const MAX_STEPS: u32 = 16;

/// Keeps recoverable declarations alongside names that syntax errors may hide.
/// Parser or budget exhaustion yields no facts rather than a partial file.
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

struct Reader<'a> {
    source: &'a str,
    budget: &'a Budget,
    /// Name and target of `namespace g = image;`
    aliases: &'a FxHashMap<&'a str, &'a str>,
    type_parameters: Vec<&'a str>,
}

/// Source of a local's type during callback inference.
#[derive(Clone, Copy)]
enum Known<'a> {
    Type(Node<'a>),
    /// A direct struct initializer with a known lexical scope.
    Constructed(Node<'a>),
    Value(Node<'a>),
    ElementOf(Node<'a>),
    /// Destructured result or trailing block parameter at a call site.
    Call(Node<'a>, Gives),
    /// No local binding. Defer lookup to the function's namespace.
    Nonlocal,
    /// A type parameter used as a value denotes a function.
    Callback(u32),
    Nested {
        end: usize,
        arity: u32,
        result: Node<'a>,
    },
    /// An untyped or ambiguous local must still shadow a global.
    Unclear,
}

#[derive(Default)]
struct Variables<'a> {
    /// Defer global lookup in intact callbacks only, never in global initializers.
    can_use_globals: bool,
    /// Ambiguous names require full scope resolution.
    known: FxHashMap<&'a str, Known<'a>>,
    /// Block parameters and locals in source order. The last visible binding wins.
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
            (None, None) if self.can_use_globals => Known::Nonlocal,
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
        let mut parameters = Vec::new();
        let mut inputs = FxHashMap::default();
        for parameter in entries(node, "parameters").filter(|child| child.kind() == "parameter") {
            let ty = parameter.child_by_field_name("type").map(|ty| {
                let written = self.written(Some(ty));
                let target = match &written {
                    Written::Reference(inner) => inner.as_ref(),
                    other => other,
                };
                if !node.has_error()
                    && (matches!(target, Written::Parameter(_))
                        || matches!(target, Written::Named { arguments, .. } if arguments.is_empty()))
                {
                    inputs.insert(ty.start_byte(), parameters.len() as u32);
                }
                written
            });
            parameters.push(Parameter {
                ty,
                has_default: parameter.child_by_field_name("default").is_some(),
            });
        }
        // Calling a coroutine does not produce its declared results directly.
        let results = all(node, "result").filter(|_| !is_coroutine);
        let (type_parameters, forwarded) = self.callbacks(node, &inputs);
        Function {
            parameters,
            results: results.map(|ty| self.written(Some(ty))).collect(),
            type_parameters,
            forwarded,
        }
    }

    fn callbacks(
        &self,
        node: Node<'_>,
        inputs: &FxHashMap<usize, u32>,
    ) -> (Vec<TypeParameter>, Vec<Forwarded>) {
        let parameters = entries(node, "type_parameters");
        let mut parameters = parameters
            .filter(|parameter| parameter.child_by_field_name("name").is_some())
            .map(|parameter| {
                let bound = parameter.child_by_field_name("bound");
                let bound = bound.filter(|bound| bound.kind() == "function_type");
                // Bounds are advisory. Prefer actual calls in the body when available.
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
        let mut forwarded = Vec::new();
        let Some(body) = node.child_by_field_name("body") else {
            return (parameters, forwarded);
        };
        let can_pass = !node.has_error() && self.text(body).contains('(');
        if parameters.is_empty() && !can_pass {
            return (parameters, forwarded);
        }
        let can_forward = !node.has_error() && self.text(body).contains("::");
        let can_specialize = !node.has_error() && self.text(body).contains('<');
        let mut calls = vec![None::<Vec<Vec<Written>>>; parameters.len()];
        let mut is_unclear = vec![false; parameters.len()];
        let mut variables = None;
        let mut block_end = 0;
        let mut nested_end = 0;
        let mut has_constructor = false;
        for call in body.descendants() {
            if !self.budget.spend(1) {
                break;
            }
            if call.kind() == "function_value" {
                block_end = block_end.max(call.end_byte());
            }
            if matches!(call.kind(), "function_declaration" | "const_for_statement") {
                nested_end = nested_end.max(call.end_byte());
            }
            // Don't build a scope map for every function with a qualified call.
            if !has_constructor
                && can_forward
                && call.kind() == "struct_literal"
                && call.start_byte() >= block_end.max(nested_end)
                && call.field_name() == Some("value")
            {
                has_constructor = true;
            }
            if call.kind() != "call_expression" {
                continue;
            }
            let Some(function) = call.child_by_field_name("function") else {
                continue;
            };
            let qualified = function.kind() == "scoped_identifier";
            let in_block = call.start_byte() < block_end;
            let named = qualified || function.kind() == "identifier";
            let relay = !in_block && !inputs.is_empty() && named;
            let scoped = qualified && can_forward && (in_block || has_constructor);
            // `run<Device>() { ... }` needs no value argument to witness `Device`.
            let explicit = named
                && can_specialize
                && entries(call, "type_arguments").any(|ty| {
                    ty.kind() == "named_type" && ty.child_by_field_name("arguments").is_none()
                });
            let callback = named
                && can_pass
                && entries(call, "arguments")
                    .last()
                    .is_some_and(|arg| matches!(arg.kind(), "identifier" | "scoped_identifier"));
            if call.start_byte() >= nested_end && (relay || scoped || explicit || callback) {
                let variables = variables.get_or_insert_with(|| self.variables(node));
                // Match the declaration itself, never just its name or generic type.
                let args = entries(call, "arguments").enumerate();
                let sources = args
                    .filter_map(|(position, arg)| {
                        if callback && arg.kind() == "scoped_identifier" {
                            return Some((position as u32, Origin::Named));
                        }
                        if arg.kind() != "identifier" {
                            return None;
                        }
                        let binding = variables.get(self.text(arg), arg.start_byte(), self.budget);
                        let origin = match binding {
                            Known::Nonlocal if callback => Origin::Named,
                            Known::Callback(slot) if callback => Origin::Callback(slot),
                            Known::Nested { end, arity, result }
                                if callback && arity > 0 && end <= arg.start_byte() =>
                            {
                                Origin::Nested {
                                    arity,
                                    result: Box::new(self.written(Some(result))),
                                }
                            }
                            Known::Nested { .. } | Known::Unclear if callback => Origin::Unclear,
                            Known::Value(value)
                                if callback && value.kind().ends_with("identifier") =>
                            {
                                Origin::Unclear
                            }
                            Known::Type(ty) if callback && ty.kind() == "function_type" => {
                                Origin::Unclear
                            }
                            Known::Call(_, Gives::Passed(_)) if scoped && in_block => {
                                Origin::Direct
                            }
                            Known::Constructed(_) if scoped && !in_block => Origin::Direct,
                            Known::Type(ty) if relay => {
                                Origin::Parameter(*inputs.get(&ty.start_byte())?)
                            }
                            _ => return None,
                        };
                        Some((position as u32, origin))
                    })
                    .collect::<Vec<_>>();
                if (explicit || !sources.is_empty())
                    && let Written::Call { call, .. } = self.of_value(call, variables, 0)
                    && self.budget.spend(forwarded.len())
                {
                    let edge = Forwarded {
                        call: *call,
                        sources,
                    };
                    if !forwarded.contains(&edge) {
                        forwarded.push(edge);
                    }
                }
            }
            if function.kind() != "identifier" {
                continue;
            }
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
        (parameters, forwarded)
    }

    fn variables(&self, function: Node<'a>) -> Variables<'a> {
        let mut variables = Variables {
            can_use_globals: !function.has_error(),
            ..Variables::default()
        };
        let parameters = function.child_by_field_name("type_parameters");
        let mut slot = 0;
        // Skip the enclosing function itself: its name is not a nested binding.
        for node in function.descendants().skip(1) {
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
                "type_parameter" | "integer_parameter" => {
                    if let Some(name) = node.child_by_field_name("name") {
                        let own = node.parent() == parameters;
                        let known = if own && node.kind() == "type_parameter" {
                            Known::Callback(slot)
                        } else {
                            Known::Unclear
                        };
                        add(name, known);
                        slot += u32::from(own);
                    }
                }
                // Require a sibling in the outer body. Deeper declarations, duplicate
                // names and shadowing locals cannot supply callback evidence.
                "function_declaration" => {
                    let mut results = all(node, "result");
                    let known = if node.parent() == function.child_by_field_name("body")
                        && node.child_by_field_name("type_parameters").is_none()
                        && node.child_by_field_name("requires").is_none()
                        && !node.children().any(|n| n.kind() == "function_modifier")
                        && let (Some(result), None) = (results.next(), results.next())
                    {
                        let parameters =
                            entries(node, "parameters").filter(|n| n.kind() == "parameter");
                        Known::Nested {
                            end: node.end_byte(),
                            arity: parameters.count() as u32,
                            result,
                        }
                    } else {
                        Known::Unclear
                    };
                    all(node, "name").for_each(|name| add(name, known));
                }
                "const_for_statement" | "const_for_initializer" | "const_for_arms" => {
                    all(node, "name").for_each(|name| add(name, Known::Unclear));
                }
                "parameter" => {
                    all(node, "name").for_each(|name| add(name, ty.unwrap_or(Known::Unclear)));
                }
                "variable_declaration" => {
                    let mut values = all(node, "value");
                    let value = values.next().filter(|_| values.next().is_none());
                    let is_alone = all(node, "name").count() == 1;
                    // A single local shadows earlier bindings only after its initializer
                    // and only for the remainder of this block. Paired initializers can
                    // already see earlier names in their declaration.
                    let block = node.parent().filter(|block| {
                        is_alone
                            && !function.has_error()
                            && matches!(block.kind(), "block" | "function_value")
                    });
                    for (position, name) in all(node, "name").enumerate() {
                        let known = match value {
                            Some(value) if block.is_some() && value.kind() == "struct_literal" => {
                                Known::Constructed(value)
                            }
                            Some(value) if is_alone => Known::Value(value),
                            Some(call) if call.kind() == "call_expression" && !node.has_error() => {
                                Known::Call(call, Gives::Result(position as u32))
                            }
                            _ => Known::Unclear,
                        };
                        let known = ty.unwrap_or(known);
                        if let Some(block) = block {
                            let blocks = variables.of_blocks.entry(self.text(name)).or_default();
                            blocks.push((node.end_byte()..block.end_byte(), known));
                        } else {
                            add(name, known);
                        }
                    }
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
                        let passed = Known::Call(node, Gives::Passed(position as u32));
                        let name = parameter.child_by_field_name("name");
                        names.extend(name.map(|name| (self.text(name), ty.unwrap_or(passed))));
                    }
                    if names.is_empty() {
                        // A potential implicit `it` depends on what this call passes
                        // to the block. It is not a written parameter declaration.
                        names.push(("it", Known::Call(node, Gives::Passed(0))));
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
        // An unqualified call must not bypass a local or nested function. Method
        // syntax does not look at variables, and initializers have no local scope.
        if function.namespace.is_none()
            && (self.type_parameters.contains(&&*function.name)
                || matches!(
                    variables.known.get(&*function.name),
                    Some(Known::Unclear | Known::Nested { .. })
                )
                || !has_receiver
                    && variables.can_use_globals
                    && !matches!(
                        variables.get(&function.name, call.start_byte(), self.budget),
                        Known::Nonlocal
                    ))
        {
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
            "call_expression" => given(value, Gives::Result(0)),
            "field_expression" => match (field("value").map(follow), field("field")) {
                (Some(of), Some(name)) if of != Written::Unknown => Written::Field {
                    of: Box::new(of),
                    name: self.text(name).into(),
                },
                _ => Written::Unknown,
            },
            "scoped_identifier" if variables.can_use_globals => Written::Variable(self.path(value)),
            "identifier" => {
                match variables.get(self.text(value), value.start_byte(), self.budget) {
                    Known::Type(ty) => self.written(Some(ty)),
                    Known::Constructed(value) | Known::Value(value) => follow(value).stored(),
                    Known::ElementOf(list) => match follow(list) {
                        Written::Unknown => Written::Unknown,
                        list => list.element(),
                    },
                    Known::Call(call, gives) => given(call, gives),
                    Known::Nonlocal => Written::Variable(self.path(value)),
                    Known::Callback(_) => Written::Function,
                    Known::Nested { .. } | Known::Unclear => Written::Unknown,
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

/// Distinguishes array and slice syntax by bracket contents.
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

    /// Default literal types for variable bindings.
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
