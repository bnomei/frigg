//! File-scoped TypeScript lookup and declaration merging. [`Checker`] loads external units
//! on demand through [`View`] queries so incremental updates track cross-file dependencies.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::LazyLock;

use frigg_scip::{Budget, Key, Name, View};
use rustc_hash::{FxHashMap, FxHashSet};
use smallvec::{SmallVec, smallvec};

use crate::TypeScript;
use crate::calls::CallCache;
use crate::facts::Order;
use crate::infer::InferCache;
use crate::ir::{
    Binding, Context, Decl, DeclKind, Expr, FileIr, Flow, Imported, Local, Meaning, ModuleKind,
    NONE, Names, Type, Unit, WORDS, flags, some,
};
use crate::members::MemberCache;
use crate::memo::{Circles, Memo};
use crate::project::{Answer, DeclId, Entity, FileAnswer, Question, Space, UnitId};
use crate::types::Types;

/// Unit-local index paired with its unit number in the [`Checker`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct At {
    pub unit: u32,
    pub index: u32,
}

impl At {
    pub(crate) fn to(self, index: u32) -> Self {
        Self { index, ..self }
    }
}

/// Uncertainty propagated through dependent lookups, ordered by severity.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Doubt {
    #[default]
    None,
    /// An unindexed source such as JavaScript may introduce otherwise undeclared names.
    Unread,
    /// A traversal limit or parse gap may hide relevant declarations.
    Cut,
}

/// Checker-local identity of a merged declaration group.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct Sym(pub u32);

/// Resolved binding or reason for the absence of a project target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Meant {
    Symbol(Sym),
    Module(Space),
    /// External package or platform binding.
    Outside,
    /// Lookup could not establish a unique meaning.
    Unknown,
}

#[derive(Debug, Clone, Copy)]
struct UnitView<'v> {
    unit: &'v Unit,
    keys: &'v [Option<Key>],
    /// Local modules use file-relative indices rather than project keys.
    module: Home,
    is_library: bool,
    is_outside: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Home {
    Own(u32),
    Other(Key),
    Library(Key),
    Nowhere,
}

pub(crate) type Table = FxHashMap<Name, SmallVec<[At; 2]>>;

pub(crate) struct Checker<'v, 'p> {
    pub(crate) view: &'v View<'p, TypeScript>,
    pub(crate) budget: &'v Budget,
    own: &'v FileIr<'v>,
    /// For each module of the file, the number of its first unit and the names of its specifiers.
    own_modules: Vec<(u32, Vec<Name>)>,
    answer: Rc<FileAnswer<'p>>,
    /// Whether strict null checking treats `undefined` as a distinct type.
    pub(crate) is_strict: Option<bool>,
    pub(crate) has_strict_functions: Option<bool>,
    /// Maps local declaration indices to pruned facts.
    orders: Vec<Option<&'v Order>>,
    /// The first units are those of the file itself.
    units: Vec<UnitView<'v>>,
    unit_ids: Vec<Option<UnitId>>,
    units_by_id: FxHashMap<UnitId, u32>,

    symbols: Vec<Rc<[At]>>,
    symbol_numbers: FxHashMap<At, Sym>,
    symbols_of: FxHashMap<At, Sym>,
    /// Symbols whose declaration lists may be incomplete.
    incomplete: FxHashSet<Sym>,
    bindings: Memo<(Home, u32, u32, Name, u8), Meant>,
    entities: Memo<At, Meant>,
    namespace_tables: FxHashMap<Sym, Rc<Table>>,
    known_globals: FxHashMap<Name, (Option<Sym>, Doubt)>,
    known_jsx: Option<(Meant, Doubt)>,
    /// The type parameters around the members of a declaration.
    around: FxHashMap<At, Rc<[At]>>,

    /// Highest uncertainty encountered since the last reset.
    pub(crate) doubt: Cell<Doubt>,
    pub(crate) circles: Circles,
    pub(crate) types: Types<'v>,
    pub(crate) inferred: InferCache,
    pub(crate) members: MemberCache,
    pub(crate) calls: CallCache,
}

static NOTHING: LazyLock<Unit> = LazyLock::new(Unit::default);

/// Larger declaration groups cannot resolve to a definite symbol.
pub(crate) const MAX_MERGED: usize = 256;

impl<'v, 'p> Checker<'v, 'p> {
    /// Requires declaration facts for the current file.
    pub(crate) fn new(
        path: &str,
        own: &'v FileIr<'v>,
        orders: &'v [Vec<Option<Order>>],
        view: &'v View<'p, TypeScript>,
    ) -> Option<Self>
    where
        'p: 'v,
    {
        let Some(Answer::File(answer)) = view.ask(Question::File(Name::of(path))) else {
            return None;
        };
        let mut units = Vec::new();
        let mut unit_ids = Vec::new();
        let mut own_modules = Vec::with_capacity(own.modules.len());
        let mut all_orders = Vec::new();
        let modules = own.modules.iter().zip(orders).zip(&answer.modules);
        for (number, ((module, orders), known)) in modules.enumerate() {
            let specifiers = module.names.specifiers.iter();
            let specifiers = specifiers.map(|text| Name::of(text)).collect();
            own_modules.push((units.len() as u32, specifiers));
            for (unit, order) in module.units.iter().zip(orders) {
                let known = order
                    .as_ref()
                    .and_then(|order| known.units.get(order.unit as usize));
                unit_ids.push(known.map(|known| known.id));
                units.push(UnitView {
                    unit,
                    keys: known.map_or(&[], |known| known.keys),
                    module: Home::Own(number as u32),
                    is_library: false,
                    is_outside: false,
                });
                all_orders.push(order.as_ref());
            }
        }
        let ids = unit_ids.iter().enumerate();
        let units_by_id = ids.filter_map(|(number, id)| Some(((*id)?, number as u32)));
        Some(Self {
            view,
            budget: view.budget(),
            own,
            own_modules,
            orders: all_orders,
            units_by_id: units_by_id.collect(),
            units,
            unit_ids,
            is_strict: answer.is_strict,
            has_strict_functions: answer.has_strict_functions,
            answer,
            symbols: Vec::new(),
            symbol_numbers: FxHashMap::default(),
            symbols_of: FxHashMap::default(),
            incomplete: FxHashSet::default(),
            bindings: FxHashMap::default(),
            entities: FxHashMap::default(),
            namespace_tables: FxHashMap::default(),
            known_globals: FxHashMap::default(),
            known_jsx: None,
            around: FxHashMap::default(),
            doubt: Cell::default(),
            circles: Circles::default(),
            types: Types::new(view.budget()),
            inferred: InferCache::default(),
            members: MemberCache::default(),
            calls: CallCache::default(),
        })
    }

    /// On depth exhaustion record a cut and return the caller's fallback.
    pub(crate) fn deeper<T>(&mut self, other: T, inner: impl FnOnce(&mut Self) -> T) -> T {
        let budget = self.budget;
        budget.deeper(|| inner(self)).unwrap_or_else(|| {
            self.cut();
            other
        })
    }

    /// Mark all dependent results inconclusive.
    pub(crate) fn cut(&self) {
        self.doubt.set(Doubt::Cut);
    }

    pub(crate) fn is_cut(&self) -> bool {
        self.doubt.get() == Doubt::Cut
    }

    pub(crate) fn add_doubt(&self, doubt: Doubt) {
        self.doubt.set(self.doubt.get().max(doubt));
    }

    pub(crate) fn spend(&self, steps: usize) -> bool {
        self.budget.spend(steps)
    }

    // Unit indexing.

    fn unit_number(&mut self, id: UnitId) -> u32 {
        if let Some(number) = self.units_by_id.get(&id) {
            return *number;
        }
        let number = self.units.len() as u32;
        let unit = match self.view.ask(Question::Unit(id)) {
            Some(Answer::Unit(info)) => UnitView {
                unit: &info.unit,
                keys: &info.keys,
                module: match info.is_library {
                    true => Home::Library(info.module),
                    false => Home::Other(info.module),
                },
                is_library: info.is_library,
                is_outside: info.is_outside,
            },
            _ => UnitView {
                unit: &NOTHING,
                keys: &[],
                module: Home::Nowhere,
                is_library: false,
                is_outside: false,
            },
        };
        self.units.push(unit);
        self.unit_ids.push(Some(id));
        self.units_by_id.insert(id, number);
        number
    }

    fn at_of(&mut self, id: DeclId) -> At {
        let unit = self.unit_number(id.unit);
        let order = self.orders.get(unit as usize).copied().flatten();
        let index = match order {
            Some(order) => order.in_file.get(id.decl as usize).copied(),
            None => Some(id.decl),
        };
        At {
            unit,
            index: index.unwrap_or(NONE),
        }
    }

    fn id_of(&self, at: At) -> Option<DeclId> {
        let unit = (*self.unit_ids.get(at.unit as usize)?)?;
        let decl = match self.orders.get(at.unit as usize) {
            Some(order) => order.as_ref()?.in_facts.get(at.index as usize).copied(),
            None => Some(at.index),
        };
        Some(DeclId {
            unit,
            decl: decl.filter(|decl| *decl != NONE)?,
        })
    }

    pub(crate) fn own_unit(&self, module: u32, unit: u32) -> u32 {
        self.own_modules[module as usize].0 + unit
    }

    pub(crate) fn is_own(&self, at: At) -> bool {
        matches!(self.units[at.unit as usize].module, Home::Own(_))
    }

    /// The symbol of a declaration, if other files can refer to it.
    pub(crate) fn key(&self, at: At) -> Option<Key> {
        let unit = &self.units[at.unit as usize];
        let index = match self.orders.get(at.unit as usize) {
            Some(order) => *order.as_ref()?.in_facts.get(at.index as usize)?,
            None => at.index,
        };
        *unit.keys.get(index as usize)?
    }

    pub(crate) fn own_module_key(&self, module: u32) -> Option<Key> {
        let module = self.answer.modules.get(module as usize);
        module.map(|module| module.key)
    }

    pub(crate) fn unit(&self, unit: u32) -> &'v Unit {
        self.units[unit as usize].unit
    }

    /// Declaration order is undefined across modules. Platform declarations come last.
    pub(crate) fn has_order(&self, first: At, other: At) -> bool {
        let of = |at: At| self.units[at.unit as usize].module;
        of(first) == of(other) || self.is_library(other)
    }

    pub(crate) fn is_library(&self, at: At) -> bool {
        self.units[at.unit as usize].is_library
    }

    pub(crate) fn decl(&self, at: At) -> &'v Decl {
        let decls = &self.unit(at.unit).decls;
        decls.get(at.index as usize).unwrap_or(&NOTHING.decls[0])
    }

    pub(crate) fn type_node(&self, at: At) -> &'v Type {
        let types = &self.unit(at.unit).types;
        types.get(at.index as usize).unwrap_or(&NOTHING.types[0])
    }

    pub(crate) fn expr_node(&self, at: At) -> &'v Expr {
        let exprs = &self.unit(at.unit).exprs;
        exprs.get(at.index as usize).unwrap_or(&NOTHING.exprs[0])
    }

    pub(crate) fn context_node(&self, at: At) -> &'v Context {
        let contexts = &self.unit(at.unit).contexts;
        let context = contexts.get(at.index as usize);
        context.unwrap_or(&NOTHING.contexts[0])
    }

    pub(crate) fn flow_node(&self, at: At) -> &'v Flow {
        let flows = &self.unit(at.unit).flows;
        flows.get(at.index as usize).unwrap_or(&NOTHING.flows[0])
    }

    /// The class, interface, object or function around a declaration that is not a namespace.
    pub(crate) fn parent(&self, at: At) -> Option<At> {
        some(self.decl(at).parent).map(|parent| at.to(parent))
    }

    /// Collect enclosing type parameters, excluding the declaration's own. Classes and
    /// interfaces also bind the `this` type.
    pub(crate) fn parameters_around(&mut self, at: At) -> Rc<[At]> {
        let Some(parent) = self.parent(at) else {
            return Rc::default();
        };
        if let Some(known) = self.around.get(&parent) {
            return Rc::clone(known);
        }
        let mut all = Vec::new();
        let mut next = Some(parent);
        while let Some(at) = next {
            let decl = self.decl(at);
            if !self.types.keep(8 * decl.type_parameters.len() + 32) {
                break;
            }
            match decl.kind {
                // Only `infer` and mapped type parameters can enclose other bindings.
                DeclKind::TypeParameter | DeclKind::Class | DeclKind::Interface => all.push(at),
                _ => {}
            }
            all.extend(decl.type_parameters.iter().map(|number| at.to(*number)));
            next = self.parent(at);
        }
        let all = Rc::from(all);
        self.around.insert(parent, Rc::clone(&all));
        all
    }

    // Symbols.

    pub(crate) fn decls(&self, sym: Sym) -> Rc<[At]> {
        Rc::clone(&self.symbols[sym.0 as usize])
    }

    /// Intern a nonempty group of merged declarations.
    fn intern(&mut self, decls: &[At]) -> Sym {
        if let Some(sym) = self.symbol_numbers.get(&decls[0]) {
            return *sym;
        }
        let sym = Sym(self.symbols.len() as u32);
        _ = self.types.keep(24 * decls.len() + 64);
        self.symbols.push(decls.into());
        self.symbol_numbers.insert(decls[0], sym);
        for decl in decls {
            self.symbols_of.entry(*decl).or_insert(sym);
        }
        sym
    }

    fn meant(&mut self, entity: Option<Answer<'_>>) -> Meant {
        match entity {
            Some(Answer::Entity(Entity::Symbol(ids))) => {
                _ = self.spend(ids.len());
                let decls = ids.iter().map(|id| self.at_of(*id));
                let decls = decls
                    .filter(|at| at.index != NONE)
                    .collect::<SmallVec<[At; 4]>>();
                match &decls[..] {
                    [] => Meant::Unknown,
                    [only] if self.decl(*only).kind == DeclKind::ImportAlias => {
                        self.meant_by_decl(*only)
                    }
                    decls => Meant::Symbol(self.intern(decls)),
                }
            }
            Some(Answer::Entity(Entity::Module(space))) => Meant::Module(space),
            Some(Answer::Entity(Entity::Outside)) => Meant::Outside,
            Some(Answer::Entity(Entity::Lost)) => self.lost(),
            _ => {
                self.add_doubt(Doubt::Unread);
                Meant::Unknown
            }
        }
    }

    /// Propagate uncertainty from a possible declaration in a parse gap.
    fn lost(&self) -> Meant {
        self.cut();
        Meant::Unknown
    }

    pub(crate) fn symbol_of(&mut self, at: At) -> Sym {
        if let Some(sym) = self.symbols_of.get(&at) {
            return *sym;
        }
        let decls = self.deeper(None, |this| this.find_merged(at));
        let decls = decls.filter(|decls| decls.contains(&at));
        // Keep the known declaration usable, but a missing member could still
        // belong to another declaration in the merge.
        let is_unknown = decls.is_none();
        let sym = self.intern(decls.as_deref().unwrap_or(&[at]));
        if is_unknown {
            self.incomplete.insert(sym);
        }
        self.symbols_of.insert(at, sym);
        sym
    }

    pub(crate) fn is_incomplete(&self, sym: Sym) -> bool {
        let is_broken = |at: &At| {
            let decl = self.decl(*at);
            decl.has(flags::BROKEN) && !decl.kind.is_function()
        };
        self.incomplete.contains(&sym) || self.decls(sym).iter().any(is_broken)
    }

    /// Collect merged declarations, returning `None` if the full set cannot be established.
    fn find_merged(&mut self, at: At) -> Option<SmallVec<[At; 4]>> {
        let decl = self.decl(at);
        if !decl.has(flags::NAMED) {
            return Some(smallvec![at]);
        }
        let is_member = self
            .parent(at)
            .is_some_and(|parent| self.decl(parent).kind != DeclKind::Namespace);
        if decl.has(flags::LOCAL) || is_member {
            let mut decls = SmallVec::new();
            let mut next = some(decl.first).unwrap_or(at.index);
            while next != NONE && self.spend(8) {
                decls.push(at.to(next));
                next = self.decl(at.to(next)).next;
            }
            return Some(decls);
        }
        if let Home::Own(module) = self.units[at.unit as usize].module
            && decl.parent == NONE
            && !self.answer.modules[module as usize].is_open
        {
            let mut decls = SmallVec::new();
            for (_, local) in self.own.modules[module as usize].names.locals_of(decl.name) {
                if let Local::Decl { unit, decl } = local
                    && self.spend(1)
                {
                    let unit = self.own_unit(module, *unit);
                    decls.push(At { unit, index: *decl });
                }
            }
            return Some(decls);
        }
        // Unit-local declarations cannot merge across files.
        let Some(id) = self.id_of(at) else {
            return Some(smallvec![at]);
        };
        let config = self.answer.config;
        match self.view.ask(Question::Merged { id, config }) {
            Some(Answer::Entity(Entity::Symbol(ids))) => {
                Some(ids.iter().map(|id| self.at_of(*id)).collect())
            }
            _ => None,
        }
    }

    pub(crate) fn meant_by_decl(&mut self, at: At) -> Meant {
        let decl = self.decl(at);
        if decl.kind == DeclKind::ImportAlias && decl.ty != NONE {
            return self.entity(at.to(decl.ty), Meaning::ANY);
        }
        Meant::Symbol(self.symbol_of(at))
    }

    /// First declaration supporting the requested meaning.
    pub(crate) fn decl_with(&self, sym: Sym, meaning: Meaning) -> Option<At> {
        let mut decls = self.symbols[sym.0 as usize].iter().copied();
        decls.find(|at| self.decl(*at).kind.meaning().overlaps(meaning))
    }

    /// An external declaration may have members beyond the project's augmentations.
    pub(crate) fn is_outside(&self, sym: Sym) -> bool {
        let decls = &self.symbols[sym.0 as usize];
        decls.iter().any(|at| {
            let unit = &self.units[at.unit as usize];
            unit.is_outside || unit.is_library
        })
    }

    pub(crate) fn namespace_table(&mut self, sym: Sym) -> Rc<Table> {
        if let Some(table) = self.namespace_tables.get(&sym) {
            return Rc::clone(table);
        }
        let mut table = Table::default();
        for at in self.decls(sym).iter() {
            let decl = self.decl(*at);
            if !matches!(decl.kind, DeclKind::Namespace | DeclKind::Enum)
                || !self.types.keep(decl.members.len() * 48)
            {
                continue;
            }
            for member in &decl.members {
                let member = at.to(*member);
                let own = self.decl(member);
                if own.kind == DeclKind::EnumMember || own.has(flags::EXPORTED | flags::AMBIENT) {
                    table.entry(own.name).or_default().push(member);
                }
            }
        }
        let table = Rc::new(table);
        self.namespace_tables.insert(sym, Rc::clone(&table));
        table
    }

    /// Look up a namespace export or enum member, allowing for merged static members.
    pub(crate) fn namespace_member(&mut self, sym: Sym, name: Name) -> Option<Meant> {
        let table = self.namespace_table(sym);
        let Some(decls) = table.get(&name) else {
            // A class can have a static member with this name.
            let is_static =
                self.is_incomplete(sym) && self.symbol_shape(sym).statics.contains_key(&name);
            if is_static || !self.is_incomplete(sym) {
                return None;
            }
            return Some(self.lost());
        };
        if self.decl(decls[0]).kind == DeclKind::ImportAlias {
            return Some(self.meant_by_decl(decls[0]));
        }
        Some(Meant::Symbol(self.intern(decls)))
    }

    // Names.

    /// Resolve a specifier relative to the unit's home module.
    fn target(&mut self, home: Home, specifier: Name) -> Meant {
        let module = match home {
            Home::Own(module) => self.own_module_key(module),
            Home::Other(key) | Home::Library(key) => Some(key),
            Home::Nowhere => None,
        };
        let Some(module) = module else {
            return Meant::Unknown;
        };
        let answer = self.view.ask(Question::Target { module, specifier });
        self.meant(answer)
    }

    pub(crate) fn target_in(&mut self, unit: u32, specifier: Name) -> Meant {
        self.target(self.units[unit as usize].module, specifier)
    }

    pub(crate) fn export(&mut self, space: Space, name: Name) -> Meant {
        match self.find_export(space, name) {
            Some(meant) => meant,
            None if space.is_partial => Meant::Outside,
            None => Meant::Unknown,
        }
    }

    pub(crate) fn find_export(&mut self, space: Space, name: Name) -> Option<Meant> {
        let module = space.key;
        let config = self.answer.config;
        let answer = self.view.ask(Question::Export {
            module,
            name,
            config,
        })?;
        Some(self.meant(Some(answer)))
    }

    pub(crate) fn imported(&mut self, module: u32, specifier: u32, name: Imported) -> Meant {
        let Some(specifier) = self.own_specifier(module, specifier) else {
            return Meant::Unknown;
        };
        let target = self.target(Home::Own(module), specifier);
        let Meant::Module(space) = target else {
            return target;
        };
        match name {
            Imported::All => target,
            Imported::Name(name) => self.export(space, name),
            Imported::Equals => self
                .find_export(space, WORDS.export_equals)
                .unwrap_or(target),
        }
    }

    pub(crate) fn own_specifier(&self, module: u32, number: u32) -> Option<Name> {
        let (_, specifiers) = self.own_modules.get(module as usize)?;
        specifiers.get(number as usize).copied()
    }

    fn own_names(&self, module: u32) -> &'v Names {
        &self.own.modules[module as usize].names
    }

    /// Only a direct, unbound `globalThis`. Even a binding resolved as Outside
    /// could be a shadowing import, so check the unpruned lexical scope.
    pub(crate) fn global_var(&self, object: At, name: Name) -> Option<Key> {
        let Expr::Name { binding, .. } = self.expr_node(object) else {
            return None;
        };
        if binding.name != WORDS.global_this
            || binding.local != NONE
            || binding.within != NONE
            || self.units[object.unit as usize].module != Home::Own(0)
            || self.own_names(0).is_broken
            || !self.own_names(0).locals_of(binding.name).is_empty()
        {
            return None;
        }
        let module = self.own_module_key(0)?;
        match self.view.ask(Question::GlobalVar { module, name })? {
            Answer::GlobalVar(key) => Some(key),
            _ => None,
        }
    }

    fn top_name(&mut self, home: Home, name: Name, meaning: Meaning) -> Meant {
        let ask = |this: &mut Self, module: Key| {
            let answer = this.view.ask(Question::Top {
                module,
                name,
                meaning: meaning.0,
                config: this.answer.config,
            });
            this.meant(answer)
        };
        let module = match home {
            Home::Own(module) => module,
            Home::Other(key) | Home::Library(key) => return ask(self, key),
            Home::Nowhere => return Meant::Unknown,
        };
        let names = self.own_names(module);
        let mut imported = None;
        for (_, local) in names.locals_of(name) {
            if !self.spend(1) {
                return Meant::Unknown;
            }
            match local {
                Local::Decl { unit, decl } => {
                    let unit = self.own_unit(module, *unit);
                    let at = At { unit, index: *decl };
                    if self.decl(at).kind.meaning().overlaps(meaning) {
                        return self.meant_by_decl(at);
                    }
                }
                Local::Import { module, name } => {
                    let own = (*module, *name);
                    if imported.replace(own).is_some_and(|other| other != own) {
                        return Meant::Unknown;
                    }
                }
            }
        }
        if let Some((specifier, name)) = imported {
            return self.imported(module, specifier, name);
        }
        if names.is_broken {
            return self.lost();
        }
        if names.kind == ModuleKind::Module {
            let answer = self.view.ask(Question::Global {
                config: self.answer.config,
                name,
                meaning: meaning.0,
            });
            return self.meant(answer);
        }
        // An augmentation sees the enclosing file's bindings and the target module's exports.
        if module != 0 && !self.own_names(0).locals_of(name).is_empty() {
            return self.top_name(Home::Own(0), name, meaning);
        }
        match self.own_module_key(module) {
            Some(key) => ask(self, key),
            None => Meant::Unknown,
        }
    }

    /// The namespace with the types of JSX elements in the file.
    pub(crate) fn jsx_namespace(&mut self) -> Meant {
        if let Some((known, doubt)) = self.known_jsx {
            self.add_doubt(doubt);
            return known;
        }
        let before = self.doubt.take();
        let module = self.own_module_key(0);
        let answer = module.and_then(|module| self.view.ask(Question::Jsx(module)));
        let found = self.meant(answer);
        self.known_jsx = Some((found, self.doubt.get()));
        self.add_doubt(before);
        found
    }

    pub(crate) fn global(&mut self, name: Name) -> Option<Sym> {
        if let Some((known, doubt)) = self.known_globals.get(&name) {
            self.add_doubt(*doubt);
            return *known;
        }
        let before = self.doubt.take();
        let answer = self.view.ask(Question::Global {
            config: self.answer.config,
            name,
            meaning: Meaning::TYPE.and(Meaning::NAMESPACE).0,
        });
        let found = match self.meant(answer) {
            Meant::Symbol(sym) => Some(sym),
            _ => None,
        };
        self.known_globals.insert(name, (found, self.doubt.get()));
        self.add_doubt(before);
        found
    }

    pub(crate) fn binding(&mut self, at: At, binding: &Binding, meaning: Meaning) -> Meant {
        if let Some(local) = some(binding.local) {
            return self.meant_by_decl(at.to(local));
        }
        let home = self.units[at.unit as usize].module;
        let unit = if binding.within == NONE { 0 } else { at.unit };
        let key = (home, unit, binding.within, binding.name, meaning.0);
        self.once(
            |this| &mut this.bindings,
            key,
            Meant::Unknown,
            |this| {
                this.deeper(Meant::Unknown, |this| {
                    this.find_binding(at, binding, meaning)
                })
            },
        )
    }

    fn find_binding(&mut self, at: At, binding: &Binding, meaning: Meaning) -> Meant {
        let mut within = binding.within;
        while let Some(index) = some(within) {
            let around = at.to(index);
            let decl = self.decl(around);
            if !self.spend(decl.members.len() / 4 + 1) {
                return Meant::Unknown;
            }
            for member in &decl.members {
                let member = at.to(*member);
                let own = self.decl(member);
                if own.name == binding.name
                    && (own.kind == DeclKind::EnumMember || own.kind.meaning().overlaps(meaning))
                {
                    return self.meant_by_decl(member);
                }
            }
            if decl.kind == DeclKind::Namespace {
                let sym = self.symbol_of(around);
                let table = self.namespace_table(sym);
                for member in table.get(&binding.name).into_iter().flatten() {
                    if !self.spend(1) {
                        return Meant::Unknown;
                    }
                    if self.decl(*member).kind.meaning().overlaps(meaning) {
                        return self.meant_by_decl(*member);
                    }
                }
                if self.is_incomplete(sym) {
                    return self.lost();
                }
            }
            within = decl.parent;
        }
        let home = self.units[at.unit as usize].module;
        self.top_name(home, binding.name, meaning)
    }

    pub(crate) fn entity(&mut self, at: At, meaning: Meaning) -> Meant {
        self.once(
            |this| &mut this.entities,
            at,
            Meant::Unknown,
            |this| {
                this.deeper(Meant::Unknown, |this| match this.type_node(at) {
                    Type::Name(binding) => this.binding(at, binding, meaning),
                    Type::Import(specifier) => this.target_in(at.unit, *specifier),
                    Type::Lost => this.lost(),
                    Type::Qualified { left, name } if *left != NONE => {
                        let left = this.entity(at.to(*left), Meaning::NAMESPACE);
                        this.entity_member(left, *name)
                    }
                    _ => Meant::Unknown,
                })
            },
        )
    }

    /// `left.name` where `left` is a namespace, a module or an enum.
    pub(crate) fn entity_member(&mut self, left: Meant, name: Name) -> Meant {
        match left {
            Meant::Symbol(sym) => match self.namespace_member(sym, name) {
                Some(found) => found,
                None if self.is_outside(sym) => Meant::Outside,
                None => Meant::Unknown,
            },
            Meant::Module(space) => self.export(space, name),
            other => other,
        }
    }

    pub(crate) fn is_declared(&self, name: Name) -> bool {
        self.view.ask(Question::Declared(name)).is_some()
    }

    /// Does the project augment an external type with this member name?
    pub(crate) fn is_added_outside(&self, name: Name) -> bool {
        self.view.ask(Question::AddedOutside(name)).is_some()
    }

    /// Could unreadable code declare this name?
    pub(crate) fn is_unsure(&self, name: Name) -> bool {
        self.view.ask(Question::Unsure(name)).is_some()
    }
}
