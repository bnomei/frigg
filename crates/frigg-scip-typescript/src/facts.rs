//! Prunes file IR to the declarations needed for cross-file resolution. Exports,
//! script globals and ambient declarations retain their transitive dependencies.
//! Other top-level declarations need only enough information to construct symbol keys.

use std::collections::VecDeque;

use frigg_scip::{Budget, Name, stored};
use rustc_hash::FxHashSet;

use crate::ir::{
    Binding, Context, Decl, DeclKind, Export, Expr, Fact, FileIr, Flow, Local, Module, ModuleKind,
    NONE, Names, Part, Type, Unit, WORDS, flags,
};

stored! {
    #[derive(Debug)]
    pub enum Facts {
        File(FileFacts),
        /// Candidate names when parsing fails for the entire file.
        Words(Vec<Name>),
        /// Raw configuration or package manifest.
        Manifest(Box<str>),
    }

    #[derive(Debug)]
    pub struct FileFacts {
        pub(crate) modules: Vec<ModuleFacts>,
        /// Names accessible from other files, including properties.
        pub(crate) declared: Vec<Name>,
        /// Names in parse gaps that could be declarations.
        pub(crate) lost: Vec<Name>,
    }

    #[derive(Debug)]
    pub(crate) struct ModuleFacts {
        pub names: Names,
        pub units: Vec<UnitFacts>,
    }

    #[derive(Debug)]
    pub(crate) struct UnitFacts {
        pub unit: Unit,
        /// Declaration spellings retained for symbol construction.
        pub texts: Vec<Box<str>>,
    }
}

/// Mapping between full and pruned unit indices.
#[derive(Debug)]
pub(crate) struct Order {
    /// Unit index in the pruned facts.
    pub unit: u32,
    /// Pruned declaration index to full index.
    pub in_file: Vec<u32>,
    /// Full declaration index to pruned index.
    pub in_facts: Vec<u32>,
}

/// Limit member names retained solely for symbol construction.
const MAX_NAMES: usize = 4_000;

/// Index remapping and pending work for one pruned table.
#[derive(Default)]
struct List {
    /// Compact index for each original index.
    numbers: Vec<u32>,
    /// Original indices in compact order.
    order: Vec<u32>,
    waiting: VecDeque<u32>,
}

impl List {
    fn number(&mut self, old: u32) -> u32 {
        if old == NONE {
            return NONE;
        }
        let index = old as usize;
        if self.numbers.len() <= index {
            self.numbers.resize(index + 1, NONE);
        }
        if self.numbers[index] == NONE {
            self.order.push(old);
            self.numbers[index] = self.order.len() as u32;
        }
        self.numbers[index]
    }

    fn want(&mut self, old: u32) -> u32 {
        let count = self.order.len();
        let number = self.number(old);
        if self.order.len() > count {
            self.waiting.push_back(old);
        }
        number
    }
}

/// Preserve the reserved zero entry when filling sparse slots.
fn put<T>(list: &mut Vec<Option<T>>, number: u32, value: T) {
    let index = number as usize;
    if list.len() <= index {
        list.resize_with(index + 1, || None);
    }
    list[index] = Some(value);
}

/// Retains a unit's reachable declarations and their dependencies.
struct Pruner<'u> {
    unit: &'u Unit,
    decls: List,
    /// Declarations requiring more than symbol spelling.
    full: FxHashSet<u32>,
    types: List,
    exprs: List,
    contexts: List,
    flows: List,
    new_decls: Vec<Option<Decl>>,
    new_types: Vec<Option<Type>>,
    new_exprs: Vec<Option<Expr>>,
    new_contexts: Vec<Option<Context>>,
    new_flows: Vec<Option<Flow>>,
    names: Vec<Name>,
}

impl<'u> Pruner<'u> {
    fn new(unit: &'u Unit) -> Self {
        Self {
            unit,
            decls: List::default(),
            full: FxHashSet::default(),
            types: List::default(),
            exprs: List::default(),
            contexts: List::default(),
            flows: List::default(),
            new_decls: Vec::new(),
            new_types: Vec::new(),
            new_exprs: Vec::new(),
            new_contexts: Vec::new(),
            new_flows: Vec::new(),
            names: Vec::new(),
        }
    }

    fn decl(&mut self, old: u32) -> u32 {
        if old != NONE && self.full.insert(old) {
            self.decls.waiting.push_back(old);
        }
        self.decls.number(old)
    }

    /// Retain both the owner of `this` and its enclosing class.
    fn owner(&mut self, old: u32) -> u32 {
        let mut at = old;
        while at != NONE {
            let decl = &self.unit.decls[at as usize];
            if decl.kind.has_members() {
                self.decl(at);
                break;
            }
            at = decl.parent;
        }
        self.decl(old)
    }

    fn all_decls(&mut self, all: &[u32]) -> Box<[u32]> {
        all.iter().map(|old| self.decl(*old)).collect()
    }

    fn all_types(&mut self, all: &[u32]) -> Box<[u32]> {
        all.iter().map(|old| self.types.want(*old)).collect()
    }

    fn all_exprs(&mut self, all: &[u32]) -> Box<[u32]> {
        all.iter().map(|old| self.exprs.want(*old)).collect()
    }

    fn binding(&mut self, binding: &Binding) -> Binding {
        if binding.local == NONE {
            self.names.push(binding.name);
        }
        Binding {
            name: binding.name,
            local: self.decl(binding.local),
            within: self.decl(binding.within),
        }
    }

    /// Retain only the name needed for symbol construction.
    fn name_of(&mut self, old: u32) -> Decl {
        let decl = &self.unit.decls[old as usize];
        let parent = self.decls.number(decl.parent);
        Decl::new(decl.kind, decl.flags, decl.name, parent)
    }

    fn whole(&mut self, old: u32) -> Decl {
        let decl = &self.unit.decls[old as usize];
        // An explicit type removes the initializer dependency for type inference.
        let is_typed = decl.ty != NONE;
        let keeps_value = match decl.kind {
            DeclKind::EnumMember => false,
            DeclKind::Class | DeclKind::Spread | DeclKind::ExportedValue => true,
            _ => !is_typed,
        };
        let keeps_context = decl.kind == DeclKind::Object
            || decl.members.iter().any(|parameter| {
                let parameter = &self.unit.decls[*parameter as usize];
                parameter.has(flags::UNTYPED)
            });
        // A return type cannot identify the callback returned directly or in a property.
        let omit_results = is_typed && !decl.has(flags::RETURNS_CALLBACK);
        let results = |all: &'u [u32]| if omit_results { &[][..] } else { all };
        Decl {
            next: self.decl(decl.next),
            first: self.decl(decl.first),
            type_parameters: self.all_decls(&decl.type_parameters),
            members: self.all_decls(&decl.members),
            ty: self.types.want(decl.ty),
            default_type: self.types.want(decl.default_type),
            value: self.exprs.want(if keeps_value { decl.value } else { NONE }),
            base_arguments: self.all_types(&decl.base_arguments),
            bases: self.all_types(&decl.bases),
            results: self.all_exprs(results(&decl.results)),
            yields: self.all_exprs(results(&decl.yields)),
            context: self
                .contexts
                .want(if keeps_context { decl.context } else { NONE }),
            ..self.name_of(old)
        }
    }

    fn ty(&mut self, ty: &Type) -> Type {
        match ty {
            Type::Keyword(_)
            | Type::Text(_)
            | Type::Number(_)
            | Type::Import(_)
            | Type::Template
            | Type::Lost => ty.clone(),
            Type::Name(binding) => Type::Name(self.binding(binding)),
            Type::Qualified { left, name } => Type::Qualified {
                left: self.types.want(*left),
                name: *name,
            },
            Type::Reference { name, arguments } => Type::Reference {
                name: self.types.want(*name),
                arguments: self.all_types(arguments),
            },
            Type::Query(expr) => Type::Query(self.exprs.want(*expr)),
            Type::ValueOf(name) => Type::ValueOf(self.types.want(*name)),
            Type::Declared(decl) => Type::Declared(self.decl(*decl)),
            Type::Array(element) => Type::Array(self.types.want(*element)),
            Type::ReadonlyArray(element) => Type::ReadonlyArray(self.types.want(*element)),
            Type::Tuple(parts) => {
                let parts = parts.iter().map(|part| Part {
                    ty: self.types.want(part.ty),
                    is_rest: part.is_rest,
                });
                Type::Tuple(parts.collect())
            }
            Type::Union(parts) => Type::Union(self.all_types(parts)),
            Type::Intersection(parts) => Type::Intersection(self.all_types(parts)),
            Type::KeyOf(inner) => Type::KeyOf(self.types.want(*inner)),
            Type::Access { object, index } => Type::Access {
                object: self.types.want(*object),
                index: self.types.want(*index),
            },
            Type::Conditional {
                check,
                extends,
                yes,
                no,
                inferred,
            } => Type::Conditional {
                check: self.types.want(*check),
                extends: self.types.want(*extends),
                yes: self.types.want(*yes),
                no: self.types.want(*no),
                inferred: self.all_decls(inferred),
            },
            Type::Infer(decl) => Type::Infer(self.decl(*decl)),
            Type::Mapped {
                parameter,
                over,
                renamed,
                template,
                optional,
            } => Type::Mapped {
                parameter: self.decl(*parameter),
                over: self.types.want(*over),
                renamed: self.types.want(*renamed),
                template: self.types.want(*template),
                optional: *optional,
            },
            Type::Predicate { name, ty, asserts } => Type::Predicate {
                name: *name,
                ty: self.types.want(*ty),
                asserts: *asserts,
            },
            Type::This(owner) => Type::This(self.owner(*owner)),
        }
    }

    fn expr(&mut self, expr: &Expr) -> Expr {
        match expr {
            Expr::Unknown
            | Expr::Lost
            | Expr::Keyword(_)
            | Expr::Text(_)
            | Expr::Number(_)
            | Expr::Import(_) => expr.clone(),
            Expr::Name { binding, flow } => Expr::Name {
                binding: self.binding(binding),
                flow: self.flows.want(*flow),
            },
            Expr::This { owner, flow } => Expr::This {
                owner: self.owner(*owner),
                flow: self.flows.want(*flow),
            },
            Expr::Super(owner) => Expr::Super(self.owner(*owner)),
            Expr::Member {
                object,
                name,
                flow,
                is_chain,
            } => Expr::Member {
                is_chain: *is_chain,
                object: self.exprs.want(*object),
                name: *name,
                flow: self.flows.want(*flow),
            },
            Expr::Element {
                object,
                index,
                flow,
            } => Expr::Element {
                object: self.exprs.want(*object),
                index: self.exprs.want(*index),
                flow: self.flows.want(*flow),
            },
            Expr::Call {
                callee,
                arguments,
                type_arguments,
                context,
                is_chain,
                is_loading,
            } => Expr::Call {
                is_chain: *is_chain,
                is_loading: *is_loading,
                callee: self.exprs.want(*callee),
                arguments: self.all_exprs(arguments),
                type_arguments: self.all_types(type_arguments),
                context: self.contexts.want(*context),
            },
            Expr::New {
                callee,
                arguments,
                type_arguments,
                context,
            } => Expr::New {
                callee: self.exprs.want(*callee),
                arguments: self.all_exprs(arguments),
                type_arguments: self.all_types(type_arguments),
                context: self.contexts.want(*context),
            },
            Expr::Jsx {
                tag,
                attributes,
                type_arguments,
            } => Expr::Jsx {
                tag: self.exprs.want(*tag),
                attributes: self.decl(*attributes),
                type_arguments: self.all_types(type_arguments),
            },
            Expr::Declared(decl) => Expr::Declared(self.decl(*decl)),
            Expr::Array { elements, is_const } => Expr::Array {
                elements: self.all_exprs(elements),
                is_const: *is_const,
            },
            Expr::Spread(inner) => Expr::Spread(self.exprs.want(*inner)),
            Expr::Typed(ty) => Expr::Typed(self.types.want(*ty)),
            Expr::Same(inner) => Expr::Same(self.exprs.want(*inner)),
            Expr::NonNull(inner) => Expr::NonNull(self.exprs.want(*inner)),
            Expr::Instantiated {
                function,
                arguments,
            } => Expr::Instantiated {
                function: self.exprs.want(*function),
                arguments: self.all_types(arguments),
            },
            Expr::Await(inner) => Expr::Await(self.exprs.want(*inner)),
            Expr::Not(inner) => Expr::Not(self.exprs.want(*inner)),
            Expr::TypeOf(inner) => Expr::TypeOf(self.exprs.want(*inner)),
            Expr::And { left, right } => Expr::And {
                left: self.exprs.want(*left),
                right: self.exprs.want(*right),
            },
            Expr::Or { left, right } => Expr::Or {
                left: self.exprs.want(*left),
                right: self.exprs.want(*right),
            },
            Expr::Choice { condition, yes, no } => Expr::Choice {
                condition: self.exprs.want(*condition),
                yes: self.exprs.want(*yes),
                no: self.exprs.want(*no),
            },
            Expr::Equals {
                left,
                right,
                is_not,
            } => Expr::Equals {
                left: self.exprs.want(*left),
                right: self.exprs.want(*right),
                is_not: *is_not,
            },
            Expr::InstanceOf { left, right } => Expr::InstanceOf {
                left: self.exprs.want(*left),
                right: self.exprs.want(*right),
            },
            Expr::In { left, right } => Expr::In {
                left: self.exprs.want(*left),
                right: self.exprs.want(*right),
            },
            Expr::Plus { left, right } => Expr::Plus {
                left: self.exprs.want(*left),
                right: self.exprs.want(*right),
            },
            Expr::Parameter(decl) => Expr::Parameter(self.decl(*decl)),
            Expr::Picked {
                source,
                name,
                default,
            } => Expr::Picked {
                source: self.exprs.want(*source),
                name: *name,
                default: self.exprs.want(*default),
            },
            Expr::Indexed {
                source,
                index,
                default,
            } => Expr::Indexed {
                source: self.exprs.want(*source),
                index: *index,
                default: self.exprs.want(*default),
            },
            Expr::Rest { source, names } => Expr::Rest {
                source: self.exprs.want(*source),
                names: names.clone(),
            },
            Expr::RestElements(source) => Expr::RestElements(self.exprs.want(*source)),
            Expr::Iterated { over, is_async } => Expr::Iterated {
                over: self.exprs.want(*over),
                is_async: *is_async,
            },
        }
    }

    fn context(&mut self, context: &Context) -> Context {
        match context {
            Context::Type(ty) => Context::Type(self.types.want(*ty)),
            Context::Argument { call, index } => Context::Argument {
                call: self.exprs.want(*call),
                index: *index,
            },
            Context::Object { context, object } => Context::Object {
                context: self.contexts.want(*context),
                object: self.decl(*object),
            },
            Context::Property { object, name } => Context::Property {
                object: self.contexts.want(*object),
                name: *name,
            },
            Context::Element { array, index } => Context::Element {
                array: self.contexts.want(*array),
                index: *index,
            },
            Context::Result(function) => Context::Result(self.decl(*function)),
            Context::Target(expr) => Context::Target(self.exprs.want(*expr)),
        }
    }

    fn flow(&mut self, flow: &Flow) -> Flow {
        let fact = match &flow.fact {
            Fact::Condition { condition, is_true } => Fact::Condition {
                condition: self.exprs.want(*condition),
                is_true: *is_true,
            },
            Fact::Asserted { call } => Fact::Asserted {
                call: self.exprs.want(*call),
            },
            Fact::Case {
                subject,
                values,
                is_one,
            } => Fact::Case {
                subject: self.exprs.want(*subject),
                values: self.all_exprs(values),
                is_one: *is_one,
            },
            Fact::Assigned { target, value } => Fact::Assigned {
                target: self.exprs.want(*target),
                value: self.exprs.want(*value),
            },
            Fact::Join { names } => Fact::Join { names: *names },
            Fact::Ended { call, other } => Fact::Ended {
                call: self.exprs.want(*call),
                other: self.flows.want(*other),
            },
            Fact::Function => Fact::Function,
        };
        Flow {
            before: self.flows.want(flow.before),
            fact,
            names: flow.names,
        }
    }

    fn run(&mut self, budget: &Budget) {
        let unit = self.unit;
        while budget.spend(1) {
            if let Some(old) = self.decls.waiting.pop_front() {
                let decl = self.whole(old);
                put(&mut self.new_decls, self.decls.number(old), decl);
            } else if let Some(old) = self.types.waiting.pop_front() {
                let ty = self.ty(&unit.types[old as usize]);
                put(&mut self.new_types, self.types.number(old), ty);
            } else if let Some(old) = self.exprs.waiting.pop_front() {
                let expr = self.expr(&unit.exprs[old as usize]);
                put(&mut self.new_exprs, self.exprs.number(old), expr);
            } else if let Some(old) = self.contexts.waiting.pop_front() {
                let context = self.context(&unit.contexts[old as usize]);
                put(&mut self.new_contexts, self.contexts.number(old), context);
            } else if let Some(old) = self.flows.waiting.pop_front() {
                let flow = self.flow(&unit.flows[old as usize]);
                put(&mut self.new_flows, self.flows.number(old), flow);
            } else {
                return;
            }
        }
    }

    fn add_names(&mut self, budget: &Budget) {
        let named = self.unit.decls.iter().enumerate().filter(|(_, decl)| {
            // Open call hints need a target key even for a private async factory.
            // Keep the callback spelling, not the factory body or its local properties.
            let callback = decl.has(flags::RETURNED_FUNCTION)
                && self.unit.decls[decl.parent as usize].has(flags::ASYNC);
            decl.has(flags::NAMED) && (!decl.has(flags::LOCAL) || callback) && has_symbol(decl)
        });
        for (old, decl) in named.take(MAX_NAMES) {
            if budget.spend(1) {
                self.decls.number(decl.parent);
                self.decls.number(old as u32);
            }
        }
        let mut number = 0;
        while let Some(old) = self.decls.order.get(number).copied() {
            number += 1;
            if !self.full.contains(&old) {
                let decl = self.name_of(old);
                put(&mut self.new_decls, number as u32, decl);
            }
        }
    }

    fn finish(self, texts: &[&str]) -> (UnitFacts, Vec<u32>, Vec<u32>) {
        fn all<T>(new: Vec<Option<T>>, nothing: Vec<T>) -> Vec<T> {
            // IDs are allocated before the corresponding entries are populated.
            let mut all = Vec::with_capacity(new.len().max(1));
            all.extend(nothing);
            all.extend(new.into_iter().skip(1).flatten());
            all
        }
        let nothing = Unit::default();
        let mut order = vec![NONE];
        order.extend(&self.decls.order);
        let texts = order.iter().map(|old| {
            let decl = &self.unit.decls[*old as usize];
            let text = if has_symbol(decl) {
                texts[*old as usize]
            } else {
                ""
            };
            text.into()
        });
        let facts = UnitFacts {
            texts: texts.collect(),
            unit: Unit {
                decls: all(self.new_decls, nothing.decls),
                function_properties: self
                    .unit
                    .function_properties
                    .iter()
                    .filter_map(|old| {
                        self.decls
                            .numbers
                            .get(*old as usize)
                            .copied()
                            .filter(|n| *n != NONE)
                    })
                    .collect(),
                types: all(self.new_types, nothing.types),
                exprs: all(self.new_exprs, nothing.exprs),
                contexts: all(self.new_contexts, nothing.contexts),
                flows: all(self.new_flows, nothing.flows),
            },
        };
        (facts, order, self.decls.numbers)
    }
}

/// Whether a declaration outside a function can have a cross-file symbol.
pub(crate) fn has_symbol(decl: &Decl) -> bool {
    match decl.kind {
        DeclKind::Parameter => decl.has(flags::PARAMETER_PROPERTY),
        kind => !matches!(
            kind,
            DeclKind::Nothing
                | DeclKind::TypeParameter
                | DeclKind::CallSignature
                | DeclKind::ConstructSignature
                | DeclKind::IndexSignature
                | DeclKind::ObjectType
                | DeclKind::Object
                | DeclKind::Spread
                | DeclKind::FunctionType
                | DeclKind::ConstructorType
        ),
    }
}

/// Export reachability within a module.
struct ModulePruner<'u, 'a> {
    module: &'u Module<'a>,
    units: Vec<Option<Pruner<'u>>>,
    known: FxHashSet<Name>,
    waiting: Vec<Name>,
}

impl<'u, 'a> ModulePruner<'u, 'a> {
    fn new(module: &'u Module<'a>) -> Self {
        Self {
            module,
            units: module.units.iter().map(|_| None).collect(),
            known: FxHashSet::default(),
            waiting: Vec::new(),
        }
    }

    fn want(&mut self, name: Name) {
        if self.known.insert(name) {
            self.waiting.push(name);
        }
    }

    fn unit(&mut self, unit: u32) -> &mut Pruner<'u> {
        let source = &self.module.units[unit as usize];
        self.units[unit as usize].get_or_insert_with(|| Pruner::new(source))
    }

    fn want_decl(&mut self, unit: u32, decl: u32, budget: &Budget) {
        let pruner = self.unit(unit);
        pruner.decl(decl);
        pruner.run(budget);
        for name in std::mem::take(&mut pruner.names) {
            self.want(name);
        }
    }

    /// Follow transitive dependencies from visible names.
    fn run(&mut self, budget: &Budget) {
        while let Some(name) = self.waiting.pop() {
            for (_, local) in self.module.names.locals_of(name) {
                if let Local::Decl { unit, decl } = local {
                    self.want_decl(*unit, *decl, budget);
                }
            }
        }
    }

    fn finish(mut self, budget: &Budget) -> (ModuleFacts, Vec<Option<Order>>) {
        // Top-level symbols need names even for declarations not reachable from exports.
        for (_, local) in &self.module.names.locals {
            if let Local::Decl { unit, .. } = local {
                self.unit(*unit);
            }
        }
        for unit in self.units.iter_mut().flatten() {
            unit.add_names(budget);
        }
        let mut names = self.module.names.clone();
        let mut units = Vec::new();
        let mut orders = Vec::with_capacity(self.units.len());
        for (unit, texts) in self.units.into_iter().zip(&self.module.texts) {
            orders.push(unit.map(|unit| {
                let (facts, in_file, in_facts) = unit.finish(texts);
                units.push(facts);
                Order {
                    unit: units.len() as u32 - 1,
                    in_file,
                    in_facts,
                }
            }));
        }
        let place = |unit: &mut u32, decl: &mut u32| {
            if let Some(order) = &orders[*unit as usize] {
                *decl = order.in_facts.get(*decl as usize).copied().unwrap_or(NONE);
                *unit = order.unit;
            }
        };
        let known = &self.known;
        names.locals.retain_mut(|(name, local)| match local {
            Local::Decl { unit, decl } => {
                place(unit, decl);
                true
            }
            Local::Import { .. } => known.contains(name),
        });
        for (_, export) in &mut names.exports {
            if let Export::Value { unit, decl } = export {
                place(unit, decl);
            }
        }
        (ModuleFacts { names, units }, orders)
    }
}

/// Return pruned cross-file facts and the per-unit maps back to full declarations.
pub(crate) fn prune(file: &FileIr<'_>, budget: &Budget) -> (FileFacts, Vec<Vec<Option<Order>>>) {
    let mut modules = file.modules.iter().map(ModulePruner::new);
    let mut modules = modules.by_ref().collect::<Vec<_>>();
    // Process nested modules first so their unresolved names can retain enclosing bindings.
    for number in (0..modules.len()).rev() {
        let module = &mut modules[number];
        let names = &module.module.names;
        if names.kind != ModuleKind::Module {
            names.locals.iter().for_each(|(name, _)| module.want(*name));
        }
        for (_, export) in &names.exports {
            match export {
                Export::Local(name) => module.want(*name),
                Export::Value { unit, decl } => module.want_decl(*unit, *decl, budget),
                Export::From { .. } => {}
            }
        }
        module.run(budget);
        if number > 0 {
            let known = module.known.iter();
            let elsewhere = known.filter(|name| names.locals_of(**name).is_empty());
            let mut elsewhere = elsewhere.copied().collect::<Vec<_>>();
            elsewhere.sort_unstable();
            elsewhere.iter().for_each(|name| modules[0].want(*name));
        }
    }
    let modules = modules.into_iter().map(|module| module.finish(budget));
    let (modules, orders) = modules.unzip();
    let facts = FileFacts {
        modules,
        declared: file.declared.clone(),
        lost: file.lost.clone(),
    };
    (facts, orders)
}

/// Symbol spelling for a declaration, including unnamed default exports.
pub(crate) fn name_or_default(decl: &Decl, text: &str) -> (Name, Box<str>) {
    if decl.has(flags::NAMED) {
        (decl.name, text.into())
    } else {
        (WORDS.default, "default".into())
    }
}
