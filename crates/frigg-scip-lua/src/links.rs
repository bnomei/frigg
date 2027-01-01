//! Lua SCIP occurrences. [`links()`] resolves project facts by ID; [`write()`] attaches
//! current source spans, including file-local declarations and references.
//! A call through a table keeps the written reference to the table. A separate
//! implicit call requires a verified `__call` on the metatable itself.

use frigg_scip::{Definition, Key, SymbolKind, Target as To, Writer, written};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::Lua;
use crate::eval::{Eval, Meaning};
use crate::facts::{Expr, ExprId, Facts, LocalKind, NONE, Name, SetKind, TableId, Type};
use crate::library::Known;
use crate::lower::Places;
use crate::project::{Project, Target};
use crate::syntax::Span;
use crate::value::{Kind, Val, Vals};
use crate::world::{Clarity, Field, SetBy};

written! {
    /// File-local fact ID, independent of byte offsets.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum Spot {
        Expr(u32),
        Set(u32),
        Type(u32),
        Class(u32),
        Alias(u32),
        Open(u32),
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub(crate) enum Link {
        Key(Key),
        Dispatch(Key),
        PossibleDispatch(Key),
        EscapedFunction(u32),
        Outside,
        Open,
        OpenAs(Box<str>),
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum DeclaredKind { Class, Alias, Function, Method, Table, Variable, Field }

    #[derive(Debug)]
    pub(crate) struct Declared {
        key: Key,
        kind: DeclaredKind,
        /// Implemented field, overridden method or parent classes.
        implements: Vec<Key>,
        of_type: Option<Key>,
    }

    /// Position-independent links that depend on project-wide evaluation.
    #[derive(Debug)]
    pub struct Links {
        module: Key,
        spots: Vec<(Spot, Link)>,
        declared: Vec<(Spot, Declared)>,
        /// Locals exported directly or through table fields.
        shared: Vec<(u32, Key)>,
        classes: Vec<(u32, Key)>,
    }
}

struct Linker<'p> {
    eval: Eval<'p>,
    implemented: FxHashMap<u32, Target>,
    /// Literal `require` to candidate symbol and spelling. Only a proven export has a value.
    imports: FxHashMap<ExprId, (Key, Name, Option<Val>)>,
    out: Links,
}

/// Returns links and remaining work. Zero remaining work signals potentially partial links.
pub(crate) fn links(project: &Project, file: u32, work: usize) -> Option<(Links, usize)> {
    let mut eval = Eval::new(project, file, work);
    let mut linker = Linker {
        implemented: eval.implemented_fields(),
        imports: FxHashMap::default(),
        eval,
        out: Links {
            module: project.keys.get(Target::File(file))?,
            spots: Vec::new(),
            declared: Vec::new(),
            shared: Vec::new(),
            classes: Vec::new(),
        },
    };
    linker.all();
    Some((linker.out, linker.eval.work()))
}

fn class_of(project: &Project, value: Vals) -> Option<Key> {
    match value.single()?.kind() {
        Kind::Class(name) => project.keys.get(Target::Class(name)),
        _ => None,
    }
}

/// A scalar overwrite may be absent from `Vals`, so check the actual writes.
fn single_field(project: &Project, table: Val, name: Name) -> Option<&Field> {
    let field = project.world.fields.get(&(table, name))?;
    let link = project.world.links.get(&table);
    (field.home_sets == 1
        && field.setters == Default::default()
        && field.alias.is_none()
        && field.rank.0 == Clarity::Only
        && !link.is_some_and(|link| link.dynamic_fields))
    .then_some(field)
}

fn raw_field(project: &Project, table: Val, name: Name) -> Option<&Field> {
    let field = single_field(project, table, name)?;
    let facts = &project.files[field.file as usize].facts;
    let set = facts.sets[field.set as usize];
    let owner = match facts.exprs[set.table as usize] {
        Expr::Local(id) => facts.exprs[facts.initializer(id)? as usize],
        expr => expr,
    };
    matches!(owner, Expr::Table(id) if table == Val::table(field.file, id)).then_some(field)
}

/// Lua reads metamethods raw, never via inherited `__index` fields.
fn raw_call(project: &Project, file: u32, table: TableId, meta: TableId) -> Option<Key> {
    let facts = &project.files[file as usize].facts;
    let link = project.world.links.get(&Val::table(file, table))?;
    let owner = Val::table(file, meta);
    let name = project.words.call;
    let field = raw_field(project, owner, name)?;
    let set = facts.sets[field.set as usize];
    if !link.dynamic_metatable
        && link.metatables.single() == Some(owner)
        && project.world.links.get(&owner).is_none()
        && let Expr::Function(id) = facts.exprs[set.value as usize]
        && field.value().single() == Some(Val::function(file, id))
        && (facts.callable_export == Some((table, meta))
            || facts.functions[id as usize].is_module_declaration)
    {
        return project.keys.get(Target::Field(owner, name));
    }
    None
}

/// Only a direct call of the unshadowed loader proves the imported table's identity.
fn literal_import(project: &Project, facts: &Facts, expr: Expr) -> Option<ExprId> {
    if let Expr::Call(call) = expr
        && call.is_direct
        && let Expr::Global(name) = facts.exprs[call.callee as usize]
        && project.text(name) == "require"
        && !project.globals.contains_key(&name)
        && let [arg] = facts.values[call.arguments.range()]
        && matches!(facts.exprs[arg as usize], Expr::Text(_))
    {
        return Some(arg);
    }
    None
}

/// A direct local or a raw field of a stable module binding. Don't follow
/// aliases, inherited fields, or the inferred values of competing writers.
fn binding(project: &Project, file: u32, expr: ExprId) -> Option<(u32, ExprId)> {
    let facts = &project.files[file as usize].facts;
    let expr = facts.exprs[expr as usize];
    if let Expr::Local(id) = expr {
        return Some((file, facts.initializer(id)?));
    }
    if let Expr::Field { base, name } = expr
        && let Expr::Local(local) = facts.exprs[base as usize]
        && let Some(owner) = project.world.files[file as usize].locals[local as usize].single()
        && let Kind::Table(home, table) = owner.kind()
    {
        let source = &project.files[home as usize].facts;
        let initial = facts.exprs[facts.initializer(local)? as usize];
        let field = raw_field(project, owner, name)?;
        let value = source.sets[field.set as usize].value;
        if file == home && initial == Expr::Table(table) {
            return Some((home, value));
        }
        if literal_import(project, facts, initial).is_some()
            && source.direct_result(0) == Some(Expr::Table(table))
        {
            return Some((home, value));
        }
    }
    None
}

/// `Made` points to a fresh copy of the factory's table, not to its metatable.
/// Prove the exact return and installation before using that parent for dispatch.
fn factory_call(project: &Project, file: u32, callee: ExprId, made: Val) -> Option<Key> {
    let Kind::Made(site, origin) = made.kind() else {
        return None;
    };
    let link = project.world.links.get(&made)?;
    if link.dynamic_metatable
        || link.is_class
        || link.metatables != Vals::NOTHING
        || binding(project, file, callee)? != (site, origin)
    {
        return None;
    }
    let Expr::Call(create) = project.files[site as usize].facts.exprs[origin as usize] else {
        return None;
    };
    let (home, expr) = binding(project, site, create.callee)?;
    let facts = &project.files[home as usize].facts;
    if create.is_direct
        && let Expr::Function(id) = facts.exprs[expr as usize]
        && facts.functions[id as usize].is_module_declaration
        && let Expr::Call(install) = facts.direct_result(id)?
        && install.is_direct
        && let Expr::Global(name) = facts.exprs[install.callee as usize]
        && project.text(name) == "setmetatable"
        && !project.globals.contains_key(&name)
        && let [base, meta] = facts.values[install.arguments.range()]
        && let Expr::Table(table) = facts.exprs[base as usize]
        && link.parents.single() == Some(Val::table(home, table))
        && let Expr::Local(local) = facts.exprs[meta as usize]
        && let Expr::Table(meta) = facts.exprs[facts.initializer(local)? as usize]
        && facts.tables[meta as usize].is_top_level
    {
        return raw_call(project, home, table, meta);
    }
    None
}

impl Linker<'_> {
    fn all(&mut self) {
        let facts = self.eval.facts;
        let project = self.eval.project;
        for (id, expr) in (0..).zip(&facts.exprs) {
            match *expr {
                Expr::Field { base, name } => {
                    let base = self.eval.eval(base);
                    let meaning = self.eval.field(base, name).0;
                    self.refer(Spot::Expr(id), meaning, name);
                }
                Expr::Global(name) => {
                    let meaning = self.eval.global(name).0;
                    self.refer(Spot::Expr(id), meaning, name);
                }
                Expr::Call(call) => self.modules(id, call),
                _ => {}
            }
        }
        let exports = project.world.files[self.eval.id as usize].export;
        for (id, set) in (0..).zip(&facts.sets) {
            // Calls through a returned table belong to the field, not to the
            // lexical function named on its right-hand side.
            let exported = set.kind == SetKind::Key
                && matches!(facts.exprs[set.table as usize], Expr::Table(table)
                    if exports.list().contains(&Val::table(self.eval.id, table)));
            if set.kind == SetKind::Computed || exported {
                self.escaped_function(set.value);
            }
            if set.name == NONE {
                continue;
            }
            let (meaning, is_definition) = self.eval.set_meaning(id);
            // A named store can hide calls too, unless the field already
            // resolves to this exact local (e.g. `M.run = run`).
            if matches!(set.kind, SetKind::Assigned | SetKind::Direct)
                && let Expr::Local(local) = facts.exprs[set.value as usize]
                && meaning != Meaning::Known(Target::Local(self.eval.id, local))
            {
                self.escaped_function(set.value);
            }
            match meaning {
                Meaning::Known(target) if is_definition => self.define(Spot::Set(id), target),
                _ => self.refer(Spot::Set(id), meaning, set.name),
            }
        }
        for (id, ty) in (0..).zip(&facts.types) {
            if let Type::Named { name, .. } | Type::Quoted(name) = *ty {
                let link = project.keys.get(Target::Class(name));
                let link = match project.is_known {
                    true => link.map_or(Link::Outside, Link::Key),
                    false => link.map_or(Link::Open, Link::Key),
                };
                self.out.spots.push((Spot::Type(id), link));
            }
        }
        for (id, class) in (0..).zip(&facts.classes) {
            self.define(Spot::Class(id), Target::Class(class.name));
        }
        for (id, alias) in (0..).zip(&facts.aliases) {
            self.define(Spot::Alias(id), Target::Class(alias.name));
        }
        if !facts.open.is_empty() {
            let locals = facts.locals.iter().map(|local| local.name);
            let locals = locals.collect::<FxHashSet<_>>();
            for (id, name) in (0..).zip(&facts.open) {
                // Recovery can mistake arbitrary words for names. Keep only plausible targets.
                if locals.contains(name)
                    || !project.world.is_complete
                    || project.declared[*name as usize]
                {
                    self.out.spots.push((Spot::Open(id), Link::Open));
                }
            }
        }
        for (id, local) in (0..).zip(&facts.locals) {
            if let Some(key) = project.keys.get(Target::Local(self.eval.id, id)) {
                self.out.shared.push((id, key));
            }
            if local.kind != LocalKind::Receiver {
                let value = self.eval.local(id);
                let class = class_of(project, value);
                self.out.classes.extend(class.map(|class| (id, class)));
            }
        }
    }

    /// A table can expose a local function under an unrelated name.
    /// Keep its lexical read, but don't claim to know where it will be called.
    fn escaped_function(&mut self, value: ExprId) {
        let facts = self.eval.facts;
        if let Expr::Local(local) = facts.exprs[value as usize]
            && !facts.locals[local as usize].is_reassigned
            && facts.assigned_function(local).is_some()
        {
            self.out
                .spots
                .push((Spot::Expr(value), Link::EscapedFunction(local)));
        }
    }

    /// Module strings, calls through imports, registrations and callable factory results.
    fn modules(&mut self, id: ExprId, call: crate::facts::Call) {
        let project = self.eval.project;
        let facts = self.eval.facts;
        let known = |value: Vals| match value.single().map(Val::kind) {
            Some(Kind::Library(id)) => Some(project.library[id as usize]),
            _ => None,
        };
        let arguments = &facts.values[call.arguments.range()];
        let callee = self.eval.eval(call.callee);
        let Some(library) = known(callee) else {
            // One possible registration is enough to rule out complete coverage.
            if !project.stored_parameters.is_empty() && !callee.is_empty() {
                let first = u32::from(call.is_method);
                for (position, &argument) in (first..).zip(arguments) {
                    if callee
                        .list()
                        .iter()
                        .any(|&function| project.stored_parameters.contains(&(function, position)))
                    {
                        self.escaped_function(argument);
                    }
                }
            }
            if project.world.is_complete
                && let Some(value) = callee.single()
                && let Some(key) = factory_call(project, self.eval.id, call.callee, value)
            {
                self.out
                    .spots
                    .push((Spot::Expr(call.callee), Link::Dispatch(key)));
            } else if matches!(facts.exprs[call.callee as usize], Expr::Field { .. }) {
                self.field_call(call.callee, callee);
            }
            self.imported_call(call.callee);
            return;
        };
        let argument = match library.known {
            Known::Require => arguments.first(),
            Known::ProtectedCall => {
                let Some(inner) = arguments
                    .first()
                    .and_then(|inner| known(self.eval.eval(*inner)))
                else {
                    return;
                };
                if inner.known != Known::Require {
                    return;
                }
                arguments.get(1 + usize::from(library.skips_handler))
            }
            _ => return,
        };
        if let Some(&argument) = argument
            && let (Meaning::Known(Target::File(file)), export) =
                self.eval.required(self.eval.id, Some(argument))
            && let Some(key) = project.keys.get(Target::File(file))
        {
            self.out.spots.push((Spot::Expr(argument), Link::Key(key)));
            // Only the first result of a real `require` can be the callable itself.
            // `pcall` returns a status first; `@module` synthesizes an unnamed call.
            let source = &project.files[file as usize].facts;
            if library.known != Known::Require
                || call.entity == NONE
                || call.is_method
                || !matches!(facts.exprs[call.callee as usize], Expr::Global(_))
                || !matches!(facts.exprs[argument as usize], Expr::Text(_))
            {
                return;
            }
            if let Some(local) = source.function_export
                && let Some(key) = project.keys.get(Target::Local(file, local))
            {
                let binding = source.locals[local as usize];
                // `Vals` omits scalars. A lone function may still compete with `nil`.
                let function = export.single().filter(|&value| {
                    source.module_returns == 1
                        && !source.is_cut
                        && !project.world.files[file as usize].is_spent
                        && !binding.is_reassigned
                        && source
                            .assigned_function(local)
                            .map(|f| Val::function(file, f))
                            == Some(value)
                });
                self.imports.insert(id, (key, binding.name, function));
            } else if project.world.is_complete
                && let Some((table, meta)) = source.callable_export
                && export.single() == Some(Val::table(file, table))
                && let Some(key) = raw_call(project, file, table, meta)
            {
                self.imports
                    .insert(id, (key, project.words.call, export.single()));
            }
        }
    }

    /// Check the path to an inferred table, including intermediate global aliases.
    /// Each hop must agree with a unique direct write or a literal module return.
    fn direct_table(&mut self, file: u32, expr: Expr, depth: u8) -> Option<Val> {
        let project = self.eval.project;
        let source = &project.files[file as usize];
        let facts = &source.facts;
        if depth == 0 || !self.eval.spend(1) || facts.has_environment || facts.is_old_module {
            return None;
        }
        let (owner, name) = match expr {
            Expr::Globals => return Some(Val::globals(file)),
            Expr::Table(table) => return Some(Val::table(file, table)),
            Expr::Local(id) => {
                let init = facts.exprs[facts.initializer(id)? as usize];
                if !matches!(init, Expr::Table(_) | Expr::Call(_)) {
                    return None;
                }
                return self.direct_table(file, init, depth - 1);
            }
            Expr::Call(_) => {
                let arg = literal_import(project, facts, expr)?;
                let (Meaning::Known(Target::File(home)), export) =
                    self.eval.required(file, Some(arg))
                else {
                    return None;
                };
                let result = project.files[home as usize].facts.direct_result(0)?;
                let value = self.direct_table(home, result, depth - 1)?;
                return (export.single() == Some(value)).then_some(value);
            }
            Expr::Global(name) => {
                let writers = project.globals.get(&name)?;
                let SetBy::One(home) = writers.seen_from(source.is_test) else {
                    return None;
                };
                let own = Val::globals(file);
                let owner = if source.is_test && project.world.fields.get(&(own, name)).is_some() {
                    own
                } else {
                    Val::globals(home)
                };
                (owner, name)
            }
            Expr::Field { base, name } => {
                let base = self.direct_table(file, facts.exprs[base as usize], depth - 1)?;
                // `__newindex` can redirect an apparently direct assignment.
                if project.world.links.get(&base).is_some() {
                    return None;
                }
                (base, name)
            }
            _ => return None,
        };
        let field = single_field(project, owner, name)?;
        let facts = &project.files[field.file as usize].facts;
        let set = facts.sets[field.set as usize];
        if set.kind != SetKind::Direct
            || set.ty != NONE
            || self.direct_table(field.file, facts.exprs[set.table as usize], depth - 1)? != owner
        {
            return None;
        }
        let value = self.direct_table(field.file, facts.exprs[set.value as usize], depth - 1)?;
        let inferred = field.value();
        (inferred.list() == [value] && (!inferred.is_open || !project.world.is_complete))
            .then_some(value)
    }

    /// Inference supplies bounded candidates, not proof. Preserve the ordinary
    /// field reference and only add a dispatch for an intact callable export.
    fn field_call(&mut self, callee: ExprId, values: Vals) {
        let project = self.eval.project;
        let world = &project.world;
        let name = project.words.call;
        let expr = self.eval.facts.exprs[callee as usize];
        // A missing file can hide another global writer. A direct chain of known
        // assignments still identifies a candidate, never a precise dispatch.
        if !world.is_complete
            && values.is_open
            && let Some(value) = self.direct_table(self.eval.id, expr, 8)
            && (values.is_empty() || values.list() == [value])
            && let Kind::Table(home, table) = value.kind()
            && let Some((export, meta)) = project.files[home as usize].facts.callable_export
            && export == table
            && let Some(key) = raw_call(project, home, table, meta)
        {
            self.out
                .spots
                .push((Spot::Expr(callee), Link::PossibleDispatch(key)));
            return;
        }
        for &value in values.list() {
            let Kind::Table(home, table) = value.kind() else {
                continue;
            };
            if !world.files[home as usize].export.list().contains(&value)
                || !world.links.get(&value).is_some_and(|link| {
                    link.metatables
                        .list()
                        .iter()
                        .any(|&meta| world.fields.get(&(meta, name)).is_some())
                })
            {
                continue;
            }
            let link = if world.is_complete
                && values.single() == Some(value)
                && let Some((export, meta)) = project.files[home as usize].facts.callable_export
                && export == table
                && let Some(key) = raw_call(project, home, table, meta)
                && self.direct_table(self.eval.id, expr, 8) == Some(value)
            {
                Link::Dispatch(key)
            } else {
                Link::OpenAs(project.text(name).into())
            };
            self.out.spots.push((Spot::Expr(callee), link));
            return;
        }
    }

    /// The local reference still belongs to the alias. Only a call also refers to
    /// the exported definition, never a read, assignment or the import itself.
    fn imported_call(&mut self, callee: ExprId) {
        let facts = self.eval.facts;
        let project = self.eval.project;
        let Expr::Local(id) = facts.exprs[callee as usize] else {
            return;
        };
        if self.imports.is_empty() {
            return;
        }
        let local = facts.locals[id as usize];
        let values = &facts.values[local.values.range()];
        for value in values {
            if !self.eval.spend(1) {
                return;
            }
            let Some(&(key, name, export)) = self.imports.get(value) else {
                continue;
            };
            let dispatch = matches!(export.map(Val::kind), Some(Kind::Table(..)));
            let link = if let Some(export) = export
                && local.kind == LocalKind::Variable
                && !local.is_reassigned
                && values.len() == 1
                && self.eval.local(id).single() == Some(export)
            {
                if dispatch {
                    Link::Dispatch(key)
                } else {
                    Link::Key(key)
                }
            } else if dispatch {
                // An uncertain table call is not a written use of `__call`.
                continue;
            } else {
                // Keep uncertain coverage under the export's original spelling,
                // even when the caller chose a different name for its alias.
                let name = project.text(name);
                if !self.eval.spend(1 + name.len() / 16) {
                    return;
                }
                Link::OpenAs(name.into())
            };
            self.out.spots.push((Spot::Expr(callee), link));
        }
    }

    fn refer(&mut self, spot: Spot, meaning: Meaning, name: Name) {
        let project = self.eval.project;
        let link = match meaning {
            Meaning::Outside => Link::Outside,
            // Only a complete project can rule out a local declaration by name.
            Meaning::Open if project.world.is_complete && !project.declared[name as usize] => {
                Link::Outside
            }
            Meaning::Known(target) => project.keys.get(target).map_or(Link::Open, Link::Key),
            Meaning::Open => Link::Open,
        };
        self.out.spots.push((spot, link));
    }

    fn define(&mut self, spot: Spot, target: Target) {
        let project = self.eval.project;
        let Some(key) = project.keys.get(target) else {
            self.out.spots.push((spot, Link::Open));
            return;
        };
        let mut declared = Declared {
            key,
            kind: DeclaredKind::Field,
            implements: Vec::new(),
            of_type: None,
        };
        match target {
            Target::Class(name) if project.classes.contains_key(&name) => {
                declared.kind = DeclaredKind::Class;
                let link = project.world.links.get(&Val::class(name));
                let parents = link.iter().flat_map(|link| link.parents.list());
                let parents = parents.filter_map(|parent| match parent.kind() {
                    Kind::Class(parent) => project.keys.get(Target::Class(parent)),
                    _ => None,
                });
                declared.implements = parents.collect();
            }
            Target::Class(_) => declared.kind = DeclaredKind::Alias,
            Target::Field(owner, name) => {
                let Some(field) = project.world.fields.get(&(owner, name)) else {
                    return;
                };
                let value = field.value();
                let is_table = |value: &Val| {
                    matches!(
                        value.kind(),
                        Kind::Table(..) | Kind::Made(..) | Kind::Class(_)
                    )
                };
                declared.kind = if field.is_function {
                    match field.takes_self {
                        true => DeclaredKind::Method,
                        false => DeclaredKind::Function,
                    }
                } else if value.list().iter().any(is_table) {
                    DeclaredKind::Table
                } else if matches!(owner.kind(), Kind::Globals(_)) {
                    DeclaredKind::Variable
                } else {
                    DeclaredKind::Field
                };
                declared.of_type = class_of(project, value);
                if field.is_function {
                    let replaced = self.eval.replaced(owner, name);
                    let replaced = replaced.and_then(|target| project.keys.get(target));
                    declared.implements.extend(replaced);
                    if let Spot::Set(id) = spot
                        && let Some(&target) = self.implemented.get(&id)
                        && let Some(contract) = project.keys.get(target)
                        && replaced != Some(contract)
                    {
                        declared.implements.push(contract);
                    }
                }
            }
            Target::File(_) | Target::Local(..) => {}
        }
        self.out.declared.push((spot, declared));
    }
}

/// Combines links with spans from the same lowering pass as `facts`. Without project
/// links, names that require cross-file resolution remain open.
pub(crate) fn write(
    path: &str,
    text: &str,
    facts: &Facts,
    places: &Places,
    links: Option<&Links>,
    out: &mut Writer<'_, Lua>,
) {
    let range = |span: Span| span.start as usize..span.end as usize;
    let span = |spot: Spot| match spot {
        Spot::Expr(id) => places.exprs.get(id as usize),
        Spot::Set(id) => places.sets.get(id as usize),
        Spot::Type(id) => places.types.get(id as usize),
        Spot::Class(id) => places.classes.get(id as usize),
        Spot::Alias(id) => places.aliases.get(id as usize),
        Spot::Open(id) => places.open.get(id as usize),
    };
    // A default span denotes a synthetic name, not an occurrence at byte zero.
    let place = |spot: Spot| span(spot).filter(|span| **span != Span::default()).copied();

    if let Some(links) = links {
        let name = path.rsplit('/').next().unwrap_or(path);
        let name = name.strip_suffix(".lua").unwrap_or(name);
        out.define(
            0..0,
            links.module,
            Definition::new(name, SymbolKind::Module),
        );
        for (spot, declared) in &links.declared {
            let Some(span) = place(*spot) else {
                continue;
            };
            let kind = match declared.kind {
                DeclaredKind::Class => SymbolKind::Class,
                DeclaredKind::Alias => SymbolKind::TypeAlias,
                DeclaredKind::Function => SymbolKind::Function,
                DeclaredKind::Method => SymbolKind::Method,
                DeclaredKind::Table => SymbolKind::Object,
                DeclaredKind::Variable => SymbolKind::Variable,
                DeclaredKind::Field => SymbolKind::Field,
            };
            let definition = Definition {
                name: &text[range(span)],
                kind,
                implements: &declared.implements,
                of_type: declared.of_type,
            };
            out.define(range(span), declared.key, definition);
        }
    }

    let mut shared = vec![None; facts.locals.len()];
    let mut classes = shared.clone();
    for (list, keys) in [
        (links.map(|links| &links.shared), &mut shared),
        (links.map(|links| &links.classes), &mut classes),
    ] {
        for (id, key) in list.into_iter().flatten() {
            if let Some(known) = keys.get_mut(*id as usize) {
                *known = Some(*key);
            }
        }
    }
    let local_target = |id| shared[id as usize].map_or(To::Local(id), To::Symbol);
    for (span, id, is_definition) in &places.locals {
        let local = facts.locals[*id as usize];
        if local.kind == LocalKind::Receiver {
            // Implicit `self` has no declaration span.
            out.outside(range(*span));
            continue;
        }
        let target = local_target(*id);
        if !is_definition {
            out.refer(range(*span), target);
            continue;
        }
        let value = match facts.values[local.values.range()] {
            [value] => Some(facts.exprs[value as usize]),
            _ => None,
        };
        let kind = match (local.kind, value) {
            (LocalKind::Parameter { .. }, _) => SymbolKind::Parameter,
            (_, Some(Expr::Function(_))) => SymbolKind::Function,
            (_, Some(Expr::Table(_))) => SymbolKind::Object,
            _ => SymbolKind::Variable,
        };
        let definition = Definition {
            of_type: classes[*id as usize],
            ..Definition::new(facts.text(local.name), kind)
        };
        out.define(range(*span), target, definition);
    }
    for (span, id, is_definition) in &places.labels {
        // Offset label IDs to avoid collisions with local variables.
        let target = To::Local(facts.locals.len() as u32 + id);
        match is_definition {
            true => {
                let name = &text[range(*span)];
                out.define(
                    range(*span),
                    target,
                    Definition::new(name, SymbolKind::Variable),
                );
            }
            false => out.refer(range(*span), target),
        }
    }

    let Some(links) = links else {
        // Lexical references were already emitted above, even without project links.
        let exprs = places
            .exprs
            .iter()
            .zip(&facts.exprs)
            .filter_map(|(span, expr)| (!matches!(expr, Expr::Local(_))).then_some(span));
        let lists = [&places.sets, &places.types, &places.open];
        for span in exprs.chain(lists.into_iter().flatten()) {
            if *span != Span::default() {
                out.open(range(*span));
            }
        }
        return;
    };
    for (spot, link) in &links.spots {
        if let Some(span) = place(*spot) {
            match link {
                Link::Key(key) => out.refer(range(span), *key),
                Link::Dispatch(key) => out.implicit_call(range(span), *key),
                Link::PossibleDispatch(key) => {
                    let at = range(span);
                    out.open_candidate(at.start, *key);
                    out.open_as(at, "__call");
                }
                Link::EscapedFunction(id) => out.escape(range(span).start, local_target(*id)),
                Link::Outside => out.outside(range(span)),
                Link::Open => out.open(range(span)),
                Link::OpenAs(name) => out.open_as(range(span), name),
            }
        }
    }
}
