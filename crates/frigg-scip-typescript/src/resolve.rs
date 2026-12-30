//! Emit TypeScript definitions, references and implementation links, distinguishing
//! unresolved project names from external symbols.

use std::ops::Range;

use frigg_scip::{Definition, Key, Name, SymbolKind, Target, View, Writer};
use rustc_hash::{FxHashMap, FxHashSet};
use smallvec::SmallVec;

use crate::TypeScript;
use crate::checker::{At, Checker, Doubt, Meant, Sym};
use crate::consumers;
use crate::facts::prune;
use crate::ir::{
    Binding, DeclKind, Expr, FileIr, Meaning, Mention, NONE, Type, WORDS, flags, some,
};
use crate::lower::read_file;
use crate::members::Lookup;
use crate::project::Space;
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
        for mention in &file.mentions {
            let span = mention.span.range();
            let at = |this: &Self, index| at_of(this, mention.module, mention.unit, index);
            self.checker.doubt.set(Doubt::None);
            match mention.what {
                Mention::Declaration(decl) => self.declaration(span, at(self, decl)),
                Mention::ObjectKey(decl) => self.object_key(span, at(self, decl)),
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
                Mention::Declaration(_) | Mention::ObjectKey(_) => {}
                Mention::Block(_) => {}
                Mention::Value(expr) => self.value(span, at(self, expr)),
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
                    self.member(span, all, name);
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
        if let Some(key) = self.checker.key(at) {
            return Some(Target::Symbol(key));
        }
        if !self.checker.is_own(at) {
            return None;
        }
        let sym = self.checker.symbol_of(at);
        let first = self.checker.decls(sym)[0];
        let next = self.locals.len() as u32;
        Some(Target::Local(*self.locals.entry(first).or_insert(next)))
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
        let is_attribute = self.checker.parent(at).is_some_and(|object| {
            let object = self.checker.decl(object);
            object.has(flags::ATTRIBUTES)
        });
        match self.expected_member(at) {
            Some(Members::Found(decls)) if !decls.contains(&at) => self.decls(span, &decls),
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
        let fitting = fitting.collect::<Vec<_>>();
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
        let mut waiting = decls.to_vec();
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

    fn member(&mut self, span: Range<usize>, ty: Ty, name: Name) {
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

    fn value(&mut self, span: Range<usize>, at: At) {
        match self.checker.expr_node(at) {
            Expr::Name { binding, .. } => {
                let meant = self.checker.binding(at, binding, Meaning::VALUE);
                self.meant(span, meant, Meaning::VALUE);
            }
            Expr::Member { object, name, .. } => {
                let object = self.checker.type_of(at.to(*object));
                self.member(span, object, *name);
            }
            Expr::Picked { source, name, .. } => {
                let source = self.checker.type_of(at.to(*source));
                self.member(span, source, *name);
            }
            _ => self.out.open(span),
        }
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
        self.member(span, object, name);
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
