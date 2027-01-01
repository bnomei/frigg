//! Emit TypeScript definitions, references and implementation links, distinguishing
//! unresolved project names from external symbols.
//!
//! A method call can name both a contract property and a callback returned by a factory.
//! Linking the callback requires tracing the receiver back to the factory call.
//! A candidate marker records a possible callback without adding a navigable link.

use std::ops::Range;

use frigg_scip::{Definition, Key, Name, SymbolKind, Target, View, Writer};
use rustc_hash::{FxHashMap, FxHashSet};
use smallvec::SmallVec;

use crate::TypeScript;
use crate::checker::{At, Checker, Doubt, Meant, Sym};
use crate::consumers;
use crate::facts::prune;
use crate::ir::{
    Binding, Context, DeclKind, Expr, FileIr, Local, Meaning, Mention, NONE, Type, WORDS, flags,
    some,
};
use crate::lower::read_file;
use crate::members::Lookup;
use crate::project::{Answer, Question, Space};
use crate::syntax::words;
use crate::types::{Data, Ty};

/// Leave references open rather than emitting a truncated target set.
const MAX_TARGETS: usize = 32;
/// Bound declaration traversal per reference.
const MAX_STEPS: usize = 1_000;

pub(crate) fn resolve(
    path: &str,
    text: &str,
    view: &View<'_, TypeScript>,
    out: &mut Writer<'_, TypeScript>,
) {
    let Some(file) = read_file(path, text) else {
        for word in words(text, 0..text.len()) {
            out.open(word);
        }
        return;
    };
    // Recreate the index maps: project keys refer to pruned declarations, while
    // references in this file use the full declaration tables.
    let (_, orders) = prune(&file, view.budget());
    let Some(checker) = Checker::new(path, &file, &orders, view) else {
        for mention in &file.mentions {
            let span = mention.span.range();
            match mention.what {
                Mention::Template => words(text, span)
                    .into_iter()
                    .for_each(|word| out.open(word)),
                _ => out.open(span),
            }
        }
        return;
    };
    if let Some(key) = checker.own_module_key(0) {
        let name = path.rsplit('/').next().unwrap_or(path);
        out.define(0..0, key, Definition::new(name, SymbolKind::Module));
    }
    let mut resolver = Resolver {
        checker,
        file: &file,
        path,
        text,
        out,
        locals: FxHashMap::default(),
        forwarded: FxHashMap::default(),
        module_receivers: FxHashMap::default(),
        escaped_imports: FxHashSet::default(),
        assigned_functions: FxHashSet::default(),
    };
    resolver.run();
}

struct Resolver<'r, 'v, 'p, 'w> {
    checker: Checker<'v, 'p>,
    file: &'v FileIr<'v>,
    path: &'v str,
    text: &'v str,
    out: &'r mut Writer<'w, TypeScript>,
    /// File-local symbol numbers keyed by the first declaration in each group.
    locals: FxHashMap<At, u32>,
    /// Source property and callback, if proven, for each returned destructuring binding.
    forwarded: FxHashMap<At, Option<(At, At)>>,
    /// Private module binding to its allowed assignment (none for `const`) and result.
    module_receivers: FxHashMap<Name, (Option<At>, At)>,
    /// An imported function can be modified through any of its import names.
    escaped_imports: FxHashSet<At>,
    /// Local assignments already reached in source order.
    assigned_functions: FxHashSet<At>,
}

/// A factory call, optionally followed by one returned binding (`t.inner`).
type Receiver = (At, Option<Name>);

#[derive(Default)]
struct Returned {
    bindings: FxHashMap<Name, (At, At)>,
    /// A called sibling copied from another object may mutate `this`.
    hints_only: bool,
}

/// Possible targets of a contextual property reference.
enum Members {
    Found(SmallVec<[At; 4]>),
    Outside,
    Unknown,
}

fn kind_of(kind: DeclKind, flags: u32) -> SymbolKind {
    match kind {
        DeclKind::Variable if flags & flags::CONST != 0 => SymbolKind::Constant,
        DeclKind::Variable | DeclKind::ExportedValue => SymbolKind::Variable,
        DeclKind::Parameter if flags & flags::PARAMETER_PROPERTY != 0 => SymbolKind::Property,
        DeclKind::Parameter => SymbolKind::Parameter,
        DeclKind::Class => SymbolKind::Class,
        DeclKind::Interface => SymbolKind::Interface,
        DeclKind::Alias => SymbolKind::TypeAlias,
        DeclKind::Enum => SymbolKind::Enum,
        DeclKind::EnumMember => SymbolKind::EnumMember,
        DeclKind::Namespace | DeclKind::ImportAlias => SymbolKind::Namespace,
        DeclKind::TypeParameter => SymbolKind::TypeParameter,
        DeclKind::Method if flags & flags::STATIC != 0 => SymbolKind::StaticMethod,
        DeclKind::Method => SymbolKind::Method,
        DeclKind::Getter => SymbolKind::Getter,
        DeclKind::Setter => SymbolKind::Setter,
        DeclKind::Constructor => SymbolKind::Constructor,
        DeclKind::Function => SymbolKind::Function,
        DeclKind::Label => SymbolKind::Label,
        _ => SymbolKind::Property,
    }
}

impl Resolver<'_, '_, '_, '_> {
    fn run(&mut self) {
        let file = self.file;
        let at_of = |this: &Self, module: u32, unit: u32, index: u32| At {
            unit: this.checker.own_unit(module, unit),
            index,
        };
        self.collect_module_receivers();
        // Key by the factory call, not the spelling of its result or a picked name.
        // A receiver must not escape. Destructuring reads the properties immediately.
        let mut receivers = FxHashMap::<Receiver, Option<FxHashSet<Name>>>::default();
        let mut picked_keys = FxHashMap::default();
        for mention in &file.mentions {
            let span = mention.span.range();
            let at = |this: &Self, index| at_of(this, mention.module, mention.unit, index);
            self.checker.doubt.set(Doubt::None);
            match mention.what {
                Mention::Declaration(decl) => self.declaration(span, at(self, decl)),
                Mention::ObjectKey(decl) => self.object_key(span, at(self, decl)),
                Mention::Value(expr) | Mention::Callee { expr, .. } => {
                    let value = at(self, expr);
                    // Only read-only receivers and the assignment itself are safe.
                    // Other bare uses include writes, argument passing and aliases.
                    if !self.module_receivers.is_empty()
                        && let Expr::Name { binding, .. } = self.checker.expr_node(value)
                        && binding.local == NONE
                    {
                        if binding.name == WORDS.eval {
                            self.module_receivers.clear();
                        } else if let Some(&(target, _)) = self.module_receivers.get(&binding.name)
                            && target != Some(value)
                        {
                            self.module_receivers.remove(&binding.name);
                        }
                    }
                    if matches!(mention.what, Mention::Value(_))
                        && let Expr::Name { binding, .. } = self.checker.expr_node(value)
                        && binding.local == NONE
                        && matches!(
                            file.modules[mention.module as usize]
                                .names
                                .locals_of(binding.name),
                            [(_, Local::Import { .. })]
                        )
                        && let Some(owner) = self.single_name(value)
                        && !self.checker.unit(owner.unit).function_properties.is_empty()
                    {
                        self.escaped_imports.insert(owner);
                    }
                    if let Expr::Picked { source, name, .. } = *self.checker.expr_node(value)
                        && matches!(self.checker.expr_node(value.to(source)), Expr::Call { .. })
                    {
                        picked_keys.insert(value, (value.to(source), name, mention.span));
                    }
                    if let Some(receiver) = self.call_result(value)
                        && matches!(self.checker.expr_node(receiver), Expr::Call { .. })
                    {
                        receivers.insert((receiver, None), None);
                    } else if matches!(mention.what, Mention::Value(_))
                        && let Expr::Member { object, name, .. } = *self.checker.expr_node(value)
                        && let Some(receiver) = self.call_result(value.to(object))
                    {
                        // A use of `t.inner` other than as a direct call receiver
                        // can expose or replace it, independently of other fields.
                        receivers.insert((receiver, Some(name)), None);
                    }
                    if let Mention::Callee { on_call, .. } = mention.what
                        && let Some((receiver, name)) = self.called_property(value, on_call)
                        && let Some(calls) = receivers
                            .entry(receiver)
                            .or_insert_with(|| Some(FxHashSet::default()))
                    {
                        calls.insert(name);
                    }
                }
                Mention::Exported(name) => {
                    self.module_receivers.remove(&name);
                }
                Mention::Unknown if !self.module_receivers.is_empty() => {
                    self.module_receivers.remove(&Name::of(&self.text[span]));
                }
                Mention::Receiver(expr) if !self.module_receivers.is_empty() => {
                    // A namespace may fall back to the outer module. Do not miss
                    // a sibling call we cannot group with the other receivers.
                    if let Expr::Name { binding, .. } = self.checker.expr_node(at(self, expr))
                        && binding.local == NONE
                        && binding.within != NONE
                    {
                        self.module_receivers.remove(&binding.name);
                    }
                }
                Mention::Block(module) => {
                    if let Some(key) = self.checker.own_module_key(module) {
                        let name = &self.text[span.clone()];
                        let definition = Definition::new(name, SymbolKind::Module);
                        self.out.define(span, key, definition);
                    }
                }
                _ => {}
            }
        }
        let mut aliases = FxHashMap::default();
        for (&receiver, calls) in &receivers {
            self.checker.doubt.set(Doubt::None);
            // A call on the outer object may replace the inner one via `this`.
            // Reject it as well as escapes of the outer object itself.
            if let Some(calls) = calls
                && (receiver.1.is_none() || !receivers.contains_key(&(receiver.0, None)))
                && let Some(callbacks) = self.returned_callbacks(receiver, calls)
                && !self.checker.is_cut()
            {
                aliases.insert(receiver, callbacks);
            }
        }
        let mut templates = FxHashSet::default();
        for mention in &file.mentions {
            let span = mention.span.range();
            if mention.what == Mention::Template {
                let view = self.checker.view;
                let (path, text) = (self.path, self.text);
                consumers::open_names(path, text, span, true, &mut templates, view, self.out);
                continue;
            }
            if self.checker.budget.is_spent() {
                let is_defined = matches!(
                    mention.what,
                    Mention::Declaration(_) | Mention::ObjectKey(_) | Mention::Block(_)
                );
                if !is_defined {
                    self.out.open(span);
                }
                continue;
            }
            let at = |this: &Self, index| at_of(this, mention.module, mention.unit, index);
            self.checker.doubt.set(Doubt::None);
            match mention.what {
                Mention::Declaration(index) => {
                    let at = at(self, index);
                    let decl = self.checker.decl(at);
                    if decl.kind == DeclKind::Function && decl.has(flags::STATIC) {
                        self.assigned_functions.insert(at);
                    }
                }
                Mention::Jump(decl) => self.decls(span, &[at(self, decl)]),
                Mention::ObjectKey(_) => {}
                Mention::Block(_) => {}
                Mention::Value(expr) | Mention::Receiver(expr) => {
                    self.value(span, at(self, expr), false)
                }
                Mention::Callee {
                    expr,
                    on_call,
                    is_stored,
                } => {
                    let callee = at(self, expr);
                    let alias =
                        self.called_property(callee, on_call)
                            .and_then(|(receiver, name)| {
                                let returned = aliases.get(&receiver)?;
                                Some((returned.bindings.get(&name)?, returned.hints_only))
                            });
                    self.value(
                        span.clone(),
                        callee,
                        alias.is_none_or(|(_, hints_only)| hints_only),
                    );
                    let key = self.named_local(callee).and_then(|local| {
                        picked_keys.get(&local.to(self.checker.decl(local).value))
                    });
                    if let Some((&(property, binding), hints_only)) = alias
                        && !self.checker.is_cut()
                    {
                        if hints_only {
                            if property != binding
                                && let Some(Target::Symbol(key)) = self.target(binding)
                            {
                                self.out.open_candidate(span.start, key);
                            }
                            continue;
                        }
                        // Member syntax already referred to the property. A bare call
                        // instead referred to its local binding, which stays distinct.
                        if property == binding {
                            if key.is_some() {
                                self.decls(span, &[property]);
                            }
                            continue;
                        }
                        let mut targets = SmallVec::<[At; 4]>::new();
                        if key.is_some() {
                            targets.push(property);
                        }
                        targets.push(binding);
                        if let Some((source_property, callback)) = self.forwarded_callback(binding)
                        {
                            targets.extend([source_property, callback]);
                        }
                        self.decls(span, &targets);
                    } else if let Some(&(call, name, key)) = key {
                        // A destructured method has a separate local caller. Only a
                        // possible callback alias leaves the original property's uses open.
                        let ty = self.checker.type_of(call);
                        let method = matches!(self.checker.property(ty, name), Lookup::Found(member)
                            if !member.is_open && !member.decls.is_empty()
                            && member.decls.iter().all(|(at, _)| self.checker.decl(*at).kind == DeclKind::Method
                                && !self.may_be_returned_method(*at)));
                        if !method {
                            self.out.open_as(span, &self.text[key.range()]);
                        }
                    } else if let Some(origin) = self.alias_origin(callee, mention.module) {
                        // `value` already linked the call to its distinct local binding.
                        self.decls(span, &[origin]);
                    } else if is_stored
                        && let Some(origin) = self.stored_callback(callee)
                        && let Some(target) = self.target(origin)
                        && !self.checker.is_cut()
                    {
                        // Only the factory is called here. The mutable slot can hide
                        // users of its result, but a later read cannot identify it.
                        self.out.escape(span.start, target);
                    }
                }
                Mention::Constructed(class) => self.constructor(span, at(self, class)),
                Mention::Type(ty, meaning) => {
                    let meant = self.checker.entity(at(self, ty), meaning);
                    self.meant(span, meant, meaning);
                }
                Mention::Key(ty) => self.key(span, at(self, ty)),
                Mention::ArgumentKey(context) => self.argument_key(span, at(self, context)),
                Mention::PickKey { pick, object, name } => {
                    self.pick_key(span, at(self, pick), at(self, object), name);
                }
                Mention::Tag(name) => {
                    let all = self.checker.jsx_type(WORDS.intrinsic_elements);
                    self.member(span, all, name, false);
                }
                Mention::Imported(specifier, name) => {
                    let meant = self.checker.imported(mention.module, specifier, name);
                    self.meant(span, meant, Meaning::ANY);
                }
                Mention::Exported(name) => {
                    let binding = Binding {
                        name,
                        local: NONE,
                        within: NONE,
                    };
                    let at = at(self, NONE);
                    let meant = self.checker.binding(at, &binding, Meaning::ANY);
                    self.meant(span, meant, Meaning::ANY);
                }
                Mention::Module(specifier) => {
                    let name = self.checker.own_specifier(mention.module, specifier);
                    let unit = self.checker.own_unit(mention.module, 0);
                    let meant = name.map(|name| self.checker.target_in(unit, name));
                    self.meant(span, meant.unwrap_or(Meant::Unknown), Meaning::ANY);
                }
                Mention::Binding(binding) => {
                    let at = at(self, NONE);
                    let meant = self.checker.binding(at, &binding, Meaning::VALUE);
                    self.meant(span, meant, Meaning::VALUE);
                }
                Mention::Template => {}
                Mention::Unknown => self.out.open(span),
            }
        }
    }

    // Definitions.

    /// Only declarations in this file may fall back to file-local symbol numbers.
    fn target(&mut self, at: At) -> Option<Target> {
        // Keys are reserved before imports resolve. Unproven callbacks and
        // non-callable siblings picked from the same result stay file-local.
        if let Some(key) = self.checker.key(at)
            && (!self.checker.decl(at).has(flags::CALLBACK_CANDIDATE)
                || self.is_returned_callback(at))
        {
            return Some(Target::Symbol(key));
        }
        if !self.checker.is_own(at) {
            return None;
        }
        let sym = self.checker.symbol_of(at);
        let first = self.checker.decls(sym)[0];
        Some(self.local_target(first))
    }

    fn local_target(&mut self, at: At) -> Target {
        let next = self.locals.len() as u32;
        Target::Local(*self.locals.entry(at).or_insert(next))
    }

    fn declaration(&mut self, span: Range<usize>, at: At) {
        let decl = self.checker.decl(at);
        if decl.kind == DeclKind::ImportAlias {
            let meant = self.checker.meant_by_decl(at);
            return self.meant(span, meant, Meaning::ANY);
        }
        let Some(target) = self.target(at) else {
            return self.out.open(span);
        };
        // `return function f() {}` exposes the value, not its private name.
        // Other returns (e.g. null) need not identify the same callback.
        if decl.kind == DeclKind::Function && decl.has(flags::RETURNED) {
            self.out.escape(span.start, target);
        }
        self.define(span, at, target);
    }

    fn define(&mut self, span: Range<usize>, at: At, target: Target) {
        let decl = self.checker.decl(at);
        let is_callback = decl.has(flags::RETURNED_WRAPPER) && matches!(target, Target::Symbol(_));
        let implements = self.implements(at);
        let is_value = matches!(
            decl.kind,
            DeclKind::Variable
                | DeclKind::Parameter
                | DeclKind::Property
                | DeclKind::Getter
                | DeclKind::ExportedValue
        );
        let of_type = is_value.then(|| self.checker.type_of_decl(at));
        let of_type = of_type.and_then(|ty| self.key_of_type(ty));
        let mut name = &self.text[span.clone()];
        if decl.kind == DeclKind::ExportedValue || !decl.has(flags::NAMED) {
            name = "default";
        }
        let kind = match some(decl.value).map(|value| self.checker.expr_node(at.to(value))) {
            // Classify `const f = () => {}` as a function for callers.
            Some(Expr::Declared(value))
                if decl.kind == DeclKind::Variable
                    && self.checker.decl(at.to(*value)).kind == DeclKind::Function =>
            {
                SymbolKind::Function
            }
            _ if is_callback => SymbolKind::Function,
            _ => kind_of(decl.kind, decl.flags),
        };
        let definition = Definition {
            name,
            kind,
            implements: &implements,
            of_type,
        };
        self.out.define(span, target, definition);
    }

    /// Project symbol of the non-nullish part of a type.
    fn key_of_type(&mut self, ty: Ty) -> Option<Key> {
        let mut ty = ty;
        if let Data::Union(_) = self.checker.types.data(ty) {
            ty = self.checker.non_null(ty);
        }
        let (sym, meaning) = match *self.checker.types.data(ty) {
            Data::Named(sym, _) | Data::Alias(sym, _) | Data::Enum(sym) => (sym, Meaning::TYPE),
            _ => return None,
        };
        let at = self.checker.decl_with(sym, meaning)?;
        let is_certain = !self.checker.is_library(at) && !self.checker.is_cut();
        self.checker.key(at).filter(|_| is_certain)
    }

    /// Collect inheritance and implementation targets for types and their members.
    fn implements(&mut self, at: At) -> Vec<Key> {
        let decl = self.checker.decl(at);
        let (class, member) = match decl.kind {
            DeclKind::Class | DeclKind::Interface => (at, None),
            DeclKind::Property
            | DeclKind::Method
            | DeclKind::Getter
            | DeclKind::Setter
            | DeclKind::Parameter
                if !decl.has(flags::STATIC) && decl.has(flags::NAMED) =>
            {
                let around = self.checker.parent(at).filter(|around| {
                    let kind = self.checker.decl(*around).kind;
                    matches!(kind, DeclKind::Class | DeclKind::Interface)
                });
                match around {
                    Some(around) => (around, Some(decl.name)),
                    None => return Vec::new(),
                }
            }
            _ => return Vec::new(),
        };
        let own = self.checker.symbol_of(class);
        let mut keys = Vec::new();
        let mut seen = FxHashSet::default();
        for ancestor in self.checker.ancestors(own).iter() {
            let decls = match member {
                None => self.checker.decls(*ancestor).to_vec(),
                Some(name) => {
                    let shape = self.checker.symbol_shape(*ancestor);
                    let decls = shape.instance.get(&name);
                    decls.map_or(Vec::new(), |decls| decls.to_vec())
                }
            };
            if !self.checker.spend(decls.len() + 1) {
                break;
            }
            for at in decls {
                let is_type = member.is_some()
                    || matches!(
                        self.checker.decl(at).kind,
                        DeclKind::Class | DeclKind::Interface
                    );
                if let Some(key) = self.checker.key(at)
                    && is_type
                    && !self.checker.is_library(at)
                    && seen.insert(key)
                {
                    keys.push(key);
                }
            }
        }
        keys
    }

    /// Match object keys to contextual members. JSX attributes reference props
    /// rather than introducing local declarations.
    fn object_key(&mut self, span: Range<usize>, at: At) {
        let decl = self.checker.decl(at);
        match self.member_beside(at) {
            Some(Members::Found(decls)) => {
                let others = decls.iter().copied().filter(|other| *other != at);
                let others = others.collect::<Vec<_>>();
                if !others.is_empty() {
                    self.decls(span.clone(), &others);
                }
            }
            Some(Members::Unknown) => self.unknown(span.clone(), decl.name),
            Some(Members::Outside) | None => {}
        }
        let object = self.checker.decl(at.to(decl.parent));
        let is_attribute = object.has(flags::ATTRIBUTES);
        match self.expected_member(at) {
            Some(Members::Found(decls)) if !decls.contains(&at) => {
                self.decls(span.clone(), &decls);
                // `list.push({ run: local })` exposes the function, but later
                // calls through the contract do not identify this particular value.
                if decl.has(flags::BINDING_PROPERTY)
                    && !is_attribute
                    && let Context::Object { context, .. } =
                        *self.checker.context_node(at.to(object.context))
                    && matches!(
                        self.checker.context_node(at.to(context)),
                        Context::Argument { .. }
                    )
                    && let Some(local) = self.named_local(at.to(decl.value))
                    && self.checker.decl(local).is_stable_function()
                    && let Some(target) = self.target(local)
                    && !self.checker.is_cut()
                {
                    self.out.escape(span.start, target);
                }
                // Reads name the contract property, but each accessor body has
                // its own definition. A project property key would merge get/set.
                if matches!(decl.kind, DeclKind::Getter | DeclKind::Setter)
                    && decl.has(flags::HAS_BODY)
                {
                    let body = self.local_target(at);
                    self.define(span, at, body);
                }
            }
            Some(Members::Outside) if is_attribute => self.outside(span),
            Some(Members::Unknown) if is_attribute => self.unknown(span, decl.name),
            expected => {
                if matches!(expected, Some(Members::Unknown)) {
                    self.unknown(span.clone(), decl.name);
                }
                self.declaration(span, at);
            }
        }
    }

    /// Resolve the property in the expected object type, or `None` without a usable context.
    fn expected_member(&mut self, at: At) -> Option<Members> {
        let (object, context_at) = self.object_around(at)?;
        let context = match self.checker.is_decided_here(context_at) {
            true => self.checker.takers(context_at, object)?,
            false => self.checker.context_type(context_at),
        };
        self.member_in(context, context_at, at)
    }

    /// For an argument of type `T & Settings`, link a property to `Settings` as well as `T`.
    fn member_beside(&mut self, at: At) -> Option<Members> {
        let (_, context_at) = self.object_around(at)?;
        if !self.checker.is_decided_here(context_at) {
            return None;
        }
        let (context, is_unsure) = self.checker.beside(context_at)?;
        // The non-generic side may itself have multiple contributing types.
        let name = self.checker.decl(at).name;
        match self.checker.property(context, name) {
            Lookup::Found(member) if member.is_open => Some(Members::Unknown),
            Lookup::No if is_unsure => Some(Members::Unknown),
            _ => self.member_in(context, context_at, at),
        }
    }

    /// Enclosing object and source of its contextual type.
    fn object_around(&self, at: At) -> Option<(At, At)> {
        let object = self.checker.parent(at)?;
        let decl = self.checker.decl(object);
        let is_expected = decl.kind == DeclKind::Object && decl.context != NONE;
        is_expected.then(|| (object, object.to(decl.context)))
    }

    fn member_in(&mut self, context: Ty, context_at: At, at: At) -> Option<Members> {
        let name = self.checker.decl(at).name;
        let context = self.checker.non_null(context);
        let found = self.checker.property(context, name);
        if self.checker.is_cut() {
            return Some(Members::Unknown);
        }
        // Do not link object keys to incidental built-ins like function `name` or array `values`.
        let is_own = match &found {
            Lookup::Found(member) => {
                let mut decls = member.decls.iter();
                decls.all(|(at, _)| self.checker.is_of_common_type(*at))
            }
            _ => true,
        };
        Some(match found {
            // `any` and `unknown` impose no named property requirements.
            _ if matches!(context, Ty::ANY | Ty::TOP)
                && !self.checker.is_result_for_unknown(context_at) =>
            {
                return None;
            }
            Lookup::Found(member)
                if member.is_open
                    && member
                        .decls
                        .iter()
                        .all(|(other, _)| *other == at || self.checker.is_library(*other)) =>
            {
                Members::Unknown
            }
            Lookup::Found(member) if !is_own => {
                _ = self.checker.spend(member.decls.len());
                Members::Found(member.decls.iter().map(|(at, _)| *at).collect())
            }
            Lookup::Found(_) | Lookup::No if self.checker.is_result_for_unknown(context_at) => {
                Members::Unknown
            }
            Lookup::Found(_) | Lookup::No => return None,
            Lookup::Outside => Members::Outside,
            Lookup::Unknown => Members::Unknown,
        })
    }

    // References.

    /// Classify an unresolved name as outside only if no doubt or project declaration remains.
    fn unknown(&mut self, span: Range<usize>, name: Name) {
        match self.checker.doubt.get() != Doubt::None || self.checker.is_declared(name) {
            true => self.out.open(span),
            false => self.out.outside(span),
        }
    }

    fn is_unsure(&self, span: &Range<usize>) -> bool {
        self.checker.is_unsure(Name::of(&self.text[span.clone()]))
    }

    /// A budget cutoff leaves even an apparently external name open.
    fn outside(&mut self, span: Range<usize>) {
        match self.checker.is_cut() {
            true => self.out.open(span),
            false => self.out.outside(span),
        }
    }

    fn meant(&mut self, span: Range<usize>, meant: Meant, meaning: Meaning) {
        match meant {
            Meant::Symbol(sym) => self.symbol(span, sym, meaning),
            Meant::Module(space) => self.module(span, space),
            Meant::Outside => self.outside(span),
            Meant::Unknown => self.out.open(span),
        }
    }

    fn module(&mut self, span: Range<usize>, space: Space) {
        match space.is_library {
            // Unparsed code may augment this library module.
            true if self.is_unsure(&span) => self.out.open(span),
            true => self.outside(span),
            false if self.checker.is_cut() => self.out.open(span),
            false => self.out.refer(span, space.key),
        }
    }

    fn symbol(&mut self, span: Range<usize>, sym: Sym, meaning: Meaning) {
        let decls = self.checker.decls(sym);
        if decls.len() > MAX_STEPS {
            return self.out.open(span);
        }
        let fitting = decls.iter().copied().filter(|at| {
            let kind = self.checker.decl(*at).kind;
            kind == DeclKind::EnumMember || kind.meaning().overlaps(meaning)
        });
        let fitting = fitting.collect::<SmallVec<[At; 4]>>();
        if fitting.is_empty() && !decls.is_empty() {
            // A value-only binding cannot resolve a type reference such as `x: y`.
            return self.out.open(span);
        }
        if fitting.iter().all(|at| self.checker.is_library(*at)) && self.is_unsure(&span) {
            // A parse gap may hide a project augmentation of this library symbol.
            return self.out.open(span);
        }
        if fitting.iter().all(|at| self.checker.is_library(*at)) {
            // Merged symbols span meanings: `String(1)` can also refer to a project
            // augmentation of `interface String`.
            return self.decls(span, &decls);
        }
        self.decls(span, &fitting);
    }

    fn decls(&mut self, span: Range<usize>, decls: &[At]) {
        let mut targets = SmallVec::<[Target; 4]>::new();
        let mut is_unknown = false;
        let mut waiting = SmallVec::<[At; 4]>::from_slice(decls);
        waiting.reverse();
        let mut steps = 0;
        while let Some(at) = waiting.pop() {
            steps += 1;
            if !self.checker.spend(targets.len() + 1)
                || steps > MAX_STEPS
                || targets.len() > MAX_TARGETS
            {
                return self.out.open(span);
            }
            if self.checker.is_library(at) {
                continue;
            }
            // Object keys can refer to properties of the contextual type.
            match self.expected_member(at) {
                Some(Members::Found(expected)) if !expected.contains(&at) => {
                    waiting.extend(expected);
                    continue;
                }
                // Unparsed code may declare the contextual member.
                Some(Members::Unknown) if self.checker.is_unsure(self.checker.decl(at).name) => {
                    return self.out.open(span);
                }
                _ => {}
            }
            match self.target(at) {
                Some(target) if targets.contains(&target) => {}
                Some(target) => targets.push(target),
                None => is_unknown = true,
            }
        }
        if targets.is_empty() && !is_unknown {
            return self.outside(span);
        }
        if targets.is_empty() || targets.len() > MAX_TARGETS || self.checker.is_cut() {
            return self.out.open(span);
        }
        for target in targets {
            self.out.refer(span.clone(), target);
        }
    }

    fn may_be_returned_method(&self, at: At) -> bool {
        let decl = self.checker.decl(at);
        if decl.kind == DeclKind::Method
            && !decl.has(flags::HAS_BODY)
            && !self.checker.is_library(at)
            && let Some(parent) = self.checker.parent(at)
            && let Some(owner) = self.checker.key(parent)
        {
            let question = Question::ReturnedMethod {
                owner,
                name: decl.name,
            };
            return self.checker.view.ask(question).is_some();
        }
        false
    }

    fn member(&mut self, span: Range<usize>, ty: Ty, name: Name, unproven_call: bool) {
        // A namespace or module member can itself denote a type or module.
        let ty = self.checker.expand(ty);
        let meant = match *self.checker.types.data(ty) {
            Data::Module(space) => Some(self.checker.export(space, name)),
            Data::Value(sym) => self.checker.namespace_member(sym, name),
            _ => None,
        };
        if let Some(meant) = meant {
            return match meant {
                Meant::Unknown => self.unknown(span, name),
                meant => self.meant(span, meant, Meaning::VALUE),
            };
        }
        match self.checker.property(ty, name) {
            Lookup::Found(member) => {
                let decls = member.decls.iter().map(|(at, _)| *at);
                let decls = decls.collect::<SmallVec<[At; 4]>>();
                // The property is known even when the receiver escaped. Do not
                // claim that the named function has no other possible callers.
                let named_callback = |&at: &At| {
                    let property = self.checker.decl(at);
                    if !property.has(flags::BINDING_PROPERTY) {
                        return None;
                    }
                    let object = self.checker.decl(at.to(property.parent));
                    if !object.has(flags::RETURNED) {
                        return None;
                    }
                    let local = self.named_local(at.to(property.value))?;
                    let decl = self.checker.decl(local);
                    (decl.parent == object.parent
                        && (decl.kind == DeclKind::Function
                            || decl.has(flags::CALLBACK_CANDIDATE)
                                && (decl.name != name
                                    || self.checker.decl(at.to(object.parent)).has(flags::ASYNC))))
                    .then_some(local)
                };
                if unproven_call && let Some(local) = decls.iter().find_map(named_callback) {
                    if decls.len() == 1
                        && !member.is_open
                        && !self.checker.is_cut()
                        && self.checker.decl(local).has(flags::CALLBACK_CANDIDATE)
                        && let Some(Target::Symbol(key)) = self.target(local)
                    {
                        // Keep the written span, but index the open call only under
                        // the callback's own name, never a namesake of the property.
                        if self.checker.decl(local).name != name
                            && let Some(Answer::CallbackName(spelling)) =
                                self.checker.view.ask(Question::CallbackName(key))
                        {
                            self.out.open_as(span.clone(), spelling);
                        } else {
                            self.out.open(span.clone());
                        }
                        // Awaited results require a proven assignment even for a hint.
                        // Only the call pass has that evidence, not this type lookup.
                        let owner = local.to(self.checker.decl(local).parent);
                        if !self.checker.decl(owner).has(flags::ASYNC) {
                            self.out.open_candidate(span.start, key);
                        }
                    } else {
                        self.out.open(span.clone());
                    }
                } else if unproven_call && decls.iter().any(|&at| self.may_be_returned_method(at)) {
                    // The contract is known, but it cannot pick a factory, even as a hint.
                    self.out.open(span.clone());
                }
                // An index signature supplies no declaration for an individual key,
                // as in `(filter as Record<string, unknown>).catch`.
                let is_unsure = member.is_open || decls.is_empty();
                match is_unsure && decls.iter().all(|at| self.checker.is_library(*at)) {
                    true => self.unknown(span, name),
                    false => self.decls(span, &decls),
                }
            }
            Lookup::Outside => self.outside(span),
            Lookup::No | Lookup::Unknown => self.unknown(span, name),
        }
    }

    fn value(&mut self, span: Range<usize>, at: At, unproven_call: bool) {
        match self.checker.expr_node(at) {
            Expr::Name { binding, .. } => {
                let meant = self.checker.binding(at, binding, Meaning::VALUE);
                self.meant(span, meant, Meaning::VALUE);
            }
            Expr::Member { object, name, .. } => {
                let object = at.to(*object);
                if let Some(key) = self.checker.global_var(object, *name) {
                    return self.out.refer(span, key);
                }
                let ty = self.checker.type_of(object);
                if let Some(property) = self.function_property(object, ty, *name) {
                    self.decls(span, &[property]);
                } else {
                    self.member(span, ty, *name, unproven_call);
                }
            }
            Expr::Picked { source, name, .. } => {
                let source = self.checker.type_of(at.to(*source));
                self.member(span, source, *name, false);
            }
            _ => self.out.open(span),
        }
    }

    /// A function type alone is not proof: `alias`, a parameter typed `typeof f`,
    /// or a conditional can share it. Require the original declaration itself.
    fn function_property(&mut self, receiver: At, ty: Ty, name: Name) -> Option<At> {
        let Data::Function(functions, _) = self.checker.types.data(ty) else {
            return None;
        };
        let [function] = **functions else {
            return None;
        };
        let properties = &self.checker.unit(function.unit).function_properties;
        if properties.is_empty() || !self.checker.spend(properties.len()) {
            return None;
        }
        let owner = self.single_name(receiver)?;
        if owner.unit != function.unit || self.escaped_imports.contains(&owner) {
            return None;
        }
        properties.iter().map(|&index| owner.to(index)).find(|&at| {
            let property = self.checker.decl(at);
            property.parent == owner.index
                && property.name == name
                && (!self.checker.is_own(at) || self.assigned_functions.contains(&at))
        })
    }

    fn named_local(&self, at: At) -> Option<At> {
        let Expr::Name { binding, .. } = self.checker.expr_node(at) else {
            return None;
        };
        Some(at.to(some(binding.local)?))
    }

    /// Gather candidates across units before checking every use for escapes.
    fn collect_module_receivers(&mut self) {
        let module = &self.file.modules[0];
        for &(unit, index) in &self.file.module_calls {
            let receiver = At {
                unit: self.checker.own_unit(0, unit),
                index,
            };
            let decl = self.checker.decl(receiver);
            if module.names.locals_of(decl.name).len() == 1 {
                self.module_receivers
                    .insert(decl.name, (None, receiver.to(decl.value)));
            }
        }
        // A setup closure can initialize an otherwise empty module binding. The
        // annotation must agree with the literal, but cannot establish its origin.
        for &(unit, target, value) in &self.file.awaited_assignments {
            self.checker.doubt.set(Doubt::None);
            let target = At {
                unit: self.checker.own_unit(0, unit),
                index: target,
            };
            let Expr::Name { binding, .. } = *self.checker.expr_node(target) else {
                continue;
            };
            let [(_, Local::Decl { unit, decl })] = *module.names.locals_of(binding.name) else {
                continue;
            };
            let receiver = At {
                unit: self.checker.own_unit(0, unit),
                index: decl,
            };
            let decl = self.checker.decl(receiver);
            if binding.local != NONE
                || binding.within != NONE
                || decl.kind != DeclKind::Variable
                || decl.value != NONE
                || decl.ty == NONE
                || decl.has(flags::EXPORTED | flags::CONST | flags::AMBIENT)
            {
                continue;
            }
            let value = target.to(value);
            let actual = self.checker.type_of(value);
            let declared = self.checker.type_of_decl(receiver);
            if matches!(self.checker.types.data(actual), Data::Members(..))
                && self.checker.expand(declared) == actual
                && !self.checker.is_cut()
            {
                self.module_receivers
                    .insert(binding.name, (Some(target), value));
            }
        }
    }

    fn call_result(&self, at: At) -> Option<At> {
        if !self.module_receivers.is_empty()
            && let Expr::Name { binding, .. } = self.checker.expr_node(at)
            && binding.local == NONE
            && binding.within == NONE
            && let Some(&(_, value)) = self.module_receivers.get(&binding.name)
            && self.checker.has_order(at, value)
        {
            return Some(value);
        }
        let value = self.direct_initializer(at)?;
        matches!(
            self.checker.expr_node(value),
            Expr::Call { .. } | Expr::Picked { .. }
        )
        .then_some(value)
    }

    fn direct_initializer(&self, at: At) -> Option<At> {
        let local = self.named_local(at)?;
        let decl = self.checker.decl(local);
        (decl.has(flags::DIRECT_INIT)
            && !decl.has(flags::REASSIGNED)
            && decl.first == NONE
            && decl.next == NONE)
            .then_some(local.to(decl.value))
    }

    /// One hop from `let alias = imported` or `let alias = make()` to an implementation.
    /// Resolve the initializer's binding, not its spelling in the call's scope.
    fn alias_origin(&mut self, callee: At, module: u32) -> Option<At> {
        let value = self.direct_initializer(callee)?;
        if let Expr::Call { .. } = self.checker.expr_node(value) {
            let make = self.single_callee(value)?;
            return self.factory_callback(make);
        }
        let Expr::Name { binding, .. } = self.checker.expr_node(value) else {
            return None;
        };
        if binding.local != NONE
            || binding.within != NONE
            || !matches!(
                self.file.modules[module as usize]
                    .names
                    .locals_of(binding.name),
                [(_, Local::Import { .. })]
            )
        {
            return None;
        }
        let origin = self.single_name(value)?;
        (!self.checker.is_library(origin) && self.checker.decl(origin).is_stable_function())
            .then_some(origin)
    }

    fn factory_callback(&self, make: At) -> Option<At> {
        let factory = self.checker.decl(make);
        // Another unit may have reassigned the factory after it was lowered.
        if !factory.is_stable_function() || !factory.has(flags::RETURNS_CALLBACK) {
            return None;
        }
        let [result] = *factory.results else {
            return None;
        };
        let origin = self.named_local(make.to(result))?;
        self.checker
            .decl(origin)
            .has(flags::RETURNED_FUNCTION)
            .then_some(origin)
    }

    /// For escape coverage only, also follow one `return nested()` through a
    /// wrapper that owns the nested factory. A shared return type is not enough.
    fn stored_callback(&mut self, callee: At) -> Option<At> {
        let make = self.single_name(callee)?;
        if let Some(origin) = self.factory_callback(make) {
            return Some(origin);
        }
        let wrapper = self.checker.decl(make);
        if !wrapper.is_stable_function() || wrapper.has(flags::ASYNC | flags::ENDS) {
            return None;
        }
        let [result] = *wrapper.results else {
            return None;
        };
        let nested = self.single_callee(make.to(result))?;
        if self.checker.parent(nested) != Some(make) {
            return None;
        }
        self.factory_callback(nested)
    }

    /// `make().f()`, `r.f()`, `r.inner.f()` and `const { f: run } = make(); run()`.
    fn called_property(&self, at: At, on_call: bool) -> Option<(Receiver, Name)> {
        if let Expr::Member { object, name, .. } = *self.checker.expr_node(at) {
            let receiver = match *self.checker.expr_node(at.to(object)) {
                Expr::Call { .. } if on_call => (at.to(object), None),
                Expr::Member { object, name, .. } => (self.call_result(at.to(object))?, Some(name)),
                _ => (self.call_result(at.to(object))?, None),
            };
            return Some((receiver, name));
        }
        let pick = self.call_result(at)?;
        let Expr::Picked {
            source,
            name,
            default: NONE,
        } = *self.checker.expr_node(pick)
        else {
            return None;
        };
        Some(((pick.to(source), None), name))
    }

    /// Only the bundled React function preserves an arrow here. Import aliases are
    /// fine; a project function with the same name or signature is not evidence.
    fn is_react_callback(&mut self, at: At) -> bool {
        let decl = self.checker.decl(at);
        decl.has(flags::RETURNED_WRAPPER)
            && self.single_callee(at.to(decl.value)).is_some_and(|hook| {
                self.checker.is_library(hook) && self.checker.decl(hook).name == WORDS.use_callback
            })
    }

    fn single_callee(&mut self, call: At) -> Option<At> {
        let Expr::Call { callee, .. } = *self.checker.expr_node(call) else {
            return None;
        };
        self.single_name(call.to(callee))
    }

    fn single_name(&mut self, callee: At) -> Option<At> {
        let Expr::Name { binding, .. } = self.checker.expr_node(callee) else {
            return None;
        };
        let Meant::Symbol(sym) = self.checker.binding(callee, binding, Meaning::VALUE) else {
            return None;
        };
        let [target] = *self.checker.decls(sym) else {
            return None;
        };
        (!self.checker.is_incomplete(sym) && !self.checker.is_cut()).then_some(target)
    }

    fn is_direct_callback(&mut self, at: At) -> bool {
        self.checker.decl(at).has(flags::RETURNED_FUNCTION) || self.is_react_callback(at)
    }

    fn is_returned_callback(&mut self, at: At) -> bool {
        self.is_direct_callback(at) || self.forwarded_callback(at).is_some()
    }

    /// Follow one `const { run: alias } = make(); return { alias }` hop. Requiring
    /// a direct callback at the source rules out cycles and longer forwarding chains.
    fn forwarded_callback(&mut self, at: At) -> Option<(At, At)> {
        let decl = self.checker.decl(at);
        if !decl.has(flags::RETURNED_PICK) {
            return None;
        }
        if let Some(origin) = self.forwarded.get(&at) {
            return *origin;
        }
        let Expr::Picked {
            source,
            name,
            default: NONE,
        } = *self.checker.expr_node(at.to(decl.value))
        else {
            return None;
        };
        let origin = self
            .returned_bindings(at.to(source), &FxHashSet::from_iter([name]))
            .and_then(|returned| returned.bindings.get(&name).copied())
            .filter(|&(_, binding)| self.is_direct_callback(binding));
        if self.checker.is_cut() {
            return None;
        }
        self.forwarded.insert(at, origin);
        origin
    }

    /// Only trace a precise call if no invoked sibling can replace a property via `this`.
    fn returned_callbacks(
        &mut self,
        (call, inner): Receiver,
        calls: &FxHashSet<Name>,
    ) -> Option<Returned> {
        let call = if let Some(name) = inner {
            let returned = self.returned_bindings(call, &FxHashSet::from_iter([name]))?;
            let &(_, binding) = returned.bindings.get(&name)?;
            let decl = self.checker.decl(binding);
            if !decl.has(flags::RETURNED) || !decl.has(flags::DIRECT_INIT) {
                return None;
            }
            binding.to(decl.value)
        } else {
            call
        };
        let callbacks = self.returned_bindings(call, calls)?;
        callbacks
            .bindings
            .values()
            .all(|&(property, binding)| property == binding || self.is_returned_callback(binding))
            .then_some(callbacks)
    }

    /// Follow only the single, freshly returned literal of this exact factory.
    /// A matching structural type is not provenance.
    fn returned_bindings(&mut self, call: At, calls: &FxHashSet<Name>) -> Option<Returned> {
        let awaited = match *self.checker.expr_node(call) {
            Expr::Await(inner) => Some(call.to(inner)),
            _ => None,
        };
        let make = self.single_callee(awaited.unwrap_or(call))?;
        let factory = self.checker.decl(make);
        let function_at = if factory.is_stable_function() {
            make
        } else if factory.kind == DeclKind::Variable
            && factory.has(flags::CONST)
            && !factory.has(flags::REASSIGNED)
            && let Expr::Declared(function) = *self.checker.expr_node(make.to(factory.value))
        {
            make.to(function)
        } else {
            return None;
        };
        let function = self.checker.decl(function_at);
        let [result] = *function.results else {
            return None;
        };
        let Expr::Declared(object) = *self.checker.expr_node(make.to(result)) else {
            return None;
        };
        let object = make.to(object);
        let literal = self.checker.decl(object);
        if function.has(flags::BROKEN | flags::ENDS | flags::GENERATOR | flags::DYNAMIC_FUNCTION)
            || function.has(flags::ASYNC) != awaited.is_some()
            || awaited.is_some() && function.ty != NONE
            || literal.kind != DeclKind::Object
            || literal.parent != function_at.index
            || !literal.has(flags::RETURNED)
            || literal.has(flags::BROKEN)
            || !self.checker.spend(literal.members.len())
        {
            return None;
        }
        let ty = self.checker.type_of(call);
        if function.ty != NONE {
            if self.checker.called_signature(call)?.at != Some(function_at) {
                return None;
            }
        } else if !matches!(self.checker.types.data(ty), Data::Members(at, _) if *at == object) {
            return None;
        }
        // Reject spreads, accessors and computed keys, including uncalled siblings.
        let mut seen = FxHashSet::default();
        let mut returned = Returned::default();
        for &index in &literal.members {
            let property = self.checker.decl(object.to(index));
            if !matches!(property.kind, DeclKind::Property | DeclKind::Method)
                || property.has(flags::COMPUTED)
                // Promise resolution can call an own or inherited `then`.
                || awaited.is_some() && (property.name == WORDS.then || property.name == WORDS.proto)
            {
                return None;
            }
            if !calls.contains(&property.name) {
                continue;
            }
            if !seen.insert(property.name) {
                return None;
            }
            // An inline method has no callback binding. It can coexist with one
            // only if invoking it cannot expose or mutate the returned receiver.
            if property.kind == DeclKind::Method {
                if !property.has(flags::HAS_BODY)
                    || property.has(flags::BROKEN | flags::DYNAMIC_FUNCTION | flags::GENERATOR)
                {
                    return None;
                }
                continue;
            }
            // In `{ collect: () => ... }` the property itself names the arrow.
            // An annotated return instead names a contract, not this implementation.
            if function.ty == NONE
                && property.name != WORDS.proto
                && let Expr::Declared(value) = *self.checker.expr_node(object.to(property.value))
                && let arrow = self.checker.decl(object.to(value))
                && arrow.has(flags::ARROW)
                && arrow.has(flags::HAS_BODY)
                && !arrow.has(flags::BROKEN)
            {
                let key = object.to(index);
                returned.bindings.insert(property.name, (key, key));
                continue;
            }
            if awaited.is_some()
                && matches!(
                    self.checker.expr_node(object.to(property.value)),
                    Expr::Member { .. }
                )
            {
                // `close: listener.close` has no proven receiver-independent body.
                returned.hints_only = true;
                continue;
            }
            if !property.has(flags::BINDING_PROPERTY) {
                return None;
            }
            // In `{ save: schedule }` only the RHS chooses the implementation.
            let binding = self.named_local(object.to(property.value))?;
            if self.checker.parent(binding) != Some(function_at) {
                return None;
            }
            // With a return annotation the property references a contextual key;
            // it does not define a property on the literal itself.
            let key = if function.ty == NONE {
                object.to(index)
            } else if let Lookup::Found(member) = self.checker.property(ty, property.name)
                && !member.is_open
                && !member.is_optional
                && let [(key, _)] = member.decls[..]
                && let contract = self.checker.decl(key)
                && (contract.kind == DeclKind::Property
                    || contract.kind == DeclKind::Method && !contract.has(flags::HAS_BODY))
                && !self.checker.is_library(key)
            {
                key
            } else {
                return None;
            };
            returned.bindings.insert(property.name, (key, binding));
        }
        (seen.len() == calls.len()).then_some(returned)
    }

    /// Record a constructor reference alongside the class reference.
    fn constructor(&mut self, span: Range<usize>, class: At) {
        let class = self.checker.type_of(class);
        if let Data::Value(sym) = *self.checker.types.data(class) {
            let shape = self.checker.symbol_shape(sym);
            if !shape.constructors.is_empty() && !self.checker.is_library(shape.constructors[0]) {
                self.decls(span, &shape.constructors);
            }
        }
    }

    /// The text in `T["x"]`.
    fn key(&mut self, span: Range<usize>, at: At) {
        let Type::Access { object, index } = self.checker.type_node(at) else {
            return self.out.open(span);
        };
        let Type::Text(name) = *self.checker.type_node(at.to(*index)) else {
            return self.out.open(span);
        };
        let object = self.checker.type_at(at.to(*object));
        self.member(span, object, name, false);
    }

    /// A missing source can hide the key constraint or the member it selects.
    fn argument_key(&mut self, span: Range<usize>, context: At) {
        if let Some((map, key)) = self.checker.argument_key(context)
            && let Lookup::Found(member) = self.checker.property(map, key)
            && let [(at, _)] = member.decls[..]
            && !member.is_open
            && !self.checker.is_private(&member)
            && !self.checker.is_library(at)
            && !self.checker.is_cut()
        {
            self.decls(span, &[at]);
        } else if self.checker.doubt.get() != Doubt::None {
            self.out.open(span);
        }
    }

    fn pick_key(&mut self, span: Range<usize>, pick: At, object: At, name: Name) {
        // A project alias or import named `Pick` need not take property keys.
        let Meant::Symbol(sym) = self.checker.entity(pick, Meaning::TYPE) else {
            return;
        };
        let Some(decl) = self.checker.decl_with(sym, Meaning::TYPE) else {
            return;
        };
        if !self.checker.is_library(decl) || self.checker.decl(decl).name != WORDS.pick {
            return;
        }
        let ty = self.checker.type_at(object);
        match self.checker.property(ty, name) {
            Lookup::Found(member) if !member.is_open && !member.decls.is_empty() => {
                let decls = member.decls.iter().map(|(at, _)| *at);
                self.decls(span, &decls.collect::<SmallVec<[At; 4]>>());
            }
            Lookup::Outside => self.outside(span),
            _ => self.out.open(span),
        }
    }
}
